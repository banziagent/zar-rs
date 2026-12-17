import gzip
import io
import json
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr
from datetime import date
from pathlib import Path
from unittest.mock import patch

from report_test_coverage import (
    Module,
    collect_rust,
    collect_cpp,
    collect_dotnet,
    collect_java,
    collect_safely,
    collect_c,
    command_failure,
    discover_modules,
    ensure_python_coverage,
    ensure_python_pytest,
    collect_lua,
    main,
    markdown,
    parse_cobertura,
    parse_coverage_py,
    parse_go_profile,
    parse_gcov,
    parse_jacoco,
    parse_luacov_report,
    parse_node_coverage,
    run,
)


class CoverageReportTests(unittest.TestCase):
    def test_gcov_merges_instrumented_lines_across_objects(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "bindings/cxxzarlib/src/stream.cpp"
            module = Module("cxxzarlib", "C++", source, "lines")
            reports = [
                {
                    "current_working_directory": str(root),
                    "files": [
                        {
                            "file": "bindings/cxxzarlib/src/stream.cpp",
                            "lines": [
                                {"line_number": 10, "count": 0},
                                {"line_number": 11, "count": 2},
                            ],
                        }
                    ],
                },
                {
                    "current_working_directory": str(root),
                    "files": [
                        {
                            "file": str(source),
                            "lines": [
                                {"line_number": 10, "count": 3},
                                {"line_number": 12, "count": 0},
                            ],
                        }
                    ],
                },
            ]

            parse_gcov(reports, [module])

            self.assertEqual(
                (module.covered, module.total, module.status), (2, 3, "Measured")
            )

    def test_cpp_collector_reports_missing_tools_without_marking_c(self):
        cpp = Module("cxxzarlib", "C++", Path("stream.cpp"), "lines")
        c = Module("luazarlib", "C", Path("lua.c"), "lines")
        with (
            patch("report_test_coverage.sys.platform", "linux"),
            patch("report_test_coverage.shutil.which", return_value=None),
        ):
            collect_cpp([cpp, c], Path("/tmp"), Path("/tmp"))
        self.assertEqual(cpp.status, "Unavailable")
        self.assertIn("g++", cpp.detail)
        self.assertEqual(c.status, "Not measured")

    def test_c_collector_runs_lua_tests_and_collects_gcov(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            package = root / "bindings/luazarlib"
            source = package / "src/luazarlib.c"
            source.parent.mkdir(parents=True)
            source.touch()
            module = Module("luazarlib", "C", source, "lines")
            commands = []

            def fake_run(command, *, cwd, **_kwargs):
                commands.append(command)
                if command[0] == "/usr/bin/pkg-config":
                    output = (
                        "-I/usr/include/lua5.4" if "--cflags" in command else "-llua5.4"
                    )
                    return subprocess.CompletedProcess(command, 0, output, "")
                if command[0] == "/usr/bin/gcc" and "-c" in command:
                    object_file = Path(command[command.index("-o") + 1])
                    object_file.touch()
                    object_file.with_suffix(".gcno").touch()
                elif command[0] == "/usr/bin/lua5.4":
                    note = root / "temp/lua-c-module/luazarlib.gcno"
                    note.with_suffix(".gcda").touch()
                elif command[0] == "/usr/bin/gcov":
                    report = {
                        "current_working_directory": str(cwd),
                        "files": [
                            {
                                "file": str(source),
                                "lines": [
                                    {"line_number": 10, "count": 1},
                                    {"line_number": 11, "count": 0},
                                ],
                            }
                        ],
                    }
                    with gzip.open(
                        cwd / "luazarlib.gcov.json.gz", "wt", encoding="utf-8"
                    ) as file:
                        json.dump(report, file)
                return subprocess.CompletedProcess(command, 0, "", "")

            with (
                patch("report_test_coverage.sys.platform", "linux"),
                patch(
                    "report_test_coverage.shutil.which",
                    side_effect=lambda name: {
                        "gcc": "/usr/bin/gcc",
                        "gcov": "/usr/bin/gcov",
                        "pkg-config": "/usr/bin/pkg-config",
                        "lua5.4": "/usr/bin/lua5.4",
                    }.get(name),
                ),
                patch("report_test_coverage.ensure_czarlib", return_value=None),
                patch("report_test_coverage.run", side_effect=fake_run),
            ):
                collect_c([module], root / "temp", root)

            self.assertEqual(
                (module.covered, module.total, module.status), (1, 2, "Measured")
            )
            self.assertEqual(
                sum(command[0] == "/usr/bin/lua5.4" for command in commands), 4
            )
            compile_command = next(command for command in commands if "-c" in command)
            self.assertIn("--coverage", compile_command)

    def test_parses_luacov_summary_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "bindings/luazarlib/luazarlib.lua"
            module = Module("luazarlib", "Lua", source, "lines")

            parse_luacov_report(
                f"Summary\nFile Hits Missed Coverage\n{source} 12 3 80.00%\nTotal 12 3 80.00%\n",
                [module],
                source,
            )

            self.assertEqual(
                (module.covered, module.total, module.status), (12, 15, "Measured")
            )

    def test_lua_collector_runs_tests_and_parses_luacov_report(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            temp = root / "temp"
            package = root / "bindings/luazarlib"
            module_dir = temp / "lua-c-module"
            module_dir.mkdir(parents=True)
            (module_dir / "_luazarlib.so").touch()
            package.mkdir(parents=True)
            source = package / "luazarlib.lua"
            source.touch()
            module = Module("luazarlib", "Lua", source, "lines")
            commands = []

            def fake_run(command, **_kwargs):
                commands.append(command)
                if command[:3] == [
                    "/usr/bin/lua5.4",
                    "-e",
                    "require('luacov.reporter').report()",
                ]:
                    report_path = (
                        Path(_kwargs["env"]["LUACOV_CONFIG"]).parent / "luacov.report"
                    )
                    report_path.write_text(
                        f"Summary\n{source} 8 2 80.00%\n",
                        encoding="utf-8",
                    )
                return subprocess.CompletedProcess(command, 0, "", "")

            with (
                patch(
                    "report_test_coverage.shutil.which",
                    side_effect=lambda name: {
                        "lua5.4": "/usr/bin/lua5.4",
                        "lua": None,
                    }.get(name),
                ),
                patch("report_test_coverage.ensure_luacov", return_value=None),
                patch("report_test_coverage.run", side_effect=fake_run),
            ):
                collect_lua([module], temp, root)

            self.assertEqual(
                (module.covered, module.total, module.status), (8, 10, "Measured")
            )
            self.assertEqual(
                [
                    command[-1]
                    for command in commands
                    if len(command) == 3 and command[1] == "-lluacov"
                ],
                [
                    "tests/test.lua",
                    "tests/test_compressed_stream.lua",
                    "tests/test_recovery_stream.lua",
                    "tests/test_rename.lua",
                ],
            )

    def test_cpp_collector_reports_test_failure_instead_of_partial_success(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            module = Module("cxxzarlib", "C++", root / "stream.cpp", "lines")

            def fake_run(command, **_kwargs):
                if command[0] == "cargo":
                    debug = root / "cxx-target/debug"
                    debug.mkdir(parents=True)
                    (debug / "libcxxzarlib.a").touch()
                    include = debug / "build/binding/out/cxxbridge/include"
                    (include / "cxxzarlib/src").mkdir(parents=True)
                    (include / "cxxzarlib/src/lib.rs.h").touch()
                    (include / "rust").mkdir()
                    (include / "rust/cxx.h").touch()
                if command[0] == str(root / "test_cpp_api"):
                    return subprocess.CompletedProcess(command, 1, "", "test failed")
                return subprocess.CompletedProcess(command, 0, "", "")

            with (
                patch("report_test_coverage.sys.platform", "linux"),
                patch(
                    "report_test_coverage.shutil.which",
                    side_effect=lambda name: f"/usr/bin/{name}",
                ),
                patch("report_test_coverage.run", side_effect=fake_run),
            ):
                collect_cpp([module], root, root)
            self.assertEqual(module.status, "Unavailable")
            self.assertIn("test_cpp_api failed", module.detail)
            self.assertIsNone(module.covered)

    def test_discovers_package_sources_but_skips_tests_and_examples(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            crate = root / "crate"
            for relative in (
                "crate/src/lib.rs",
                "bindings/pyzarlib/python/pyzarlib/__init__.py",
                "bindings/pyzarlib/python/pyzarlib/examples/demo.py",
                "bindings/wasizarlib/nodejs/index.js",
                "bindings/wasizarlib/nodejs/examples/demo.mjs",
            ):
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            packages = [{"manifest_path": str(crate / "Cargo.toml"), "name": "core"}]

            modules = discover_modules(root, packages)

            paths = {module.path.relative_to(root).as_posix() for module in modules}
            self.assertIn("crate/src/lib.rs", paths)
            self.assertIn("bindings/pyzarlib/python/pyzarlib/__init__.py", paths)
            self.assertIn("bindings/wasizarlib/nodejs/index.js", paths)
            self.assertNotIn(
                "bindings/pyzarlib/python/pyzarlib/examples/demo.py", paths
            )
            self.assertNotIn("bindings/wasizarlib/nodejs/examples/demo.mjs", paths)

    def test_parses_python_coverage_paths_relative_to_binding_root(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / "bindings/pyzarlib/python/pyzarlib/cli.py"
            module = Module("pyzarlib", "Python", path, "lines")

            parse_coverage_py(
                {
                    "files": {
                        "python/pyzarlib/cli.py": {
                            "summary": {"covered_lines": 7, "num_statements": 10}
                        }
                    }
                },
                [module],
                root / "bindings/pyzarlib",
            )

            self.assertEqual(
                (module.covered, module.total, module.status), (7, 10, "Measured")
            )

    def test_installs_missing_python_coverage_into_temporary_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            calls = []

            def fake_run(command, *, cwd, env=None, **_kwargs):
                calls.append((command, env))
                if command[1:3] == ["-m", "pip"]:
                    self.assertIn("--target", command)
                    return subprocess.CompletedProcess(command, 0, "", "")
                if env and "python-coverage" in env.get("PYTHONPATH", ""):
                    return subprocess.CompletedProcess(command, 0, "", "")
                return subprocess.CompletedProcess(
                    command, 1, "", "No module named coverage"
                )

            output = io.StringIO()
            with (
                patch("report_test_coverage.run", side_effect=fake_run),
                redirect_stderr(output),
            ):
                env, error = ensure_python_coverage(root / "temp", root)

            self.assertIsNone(error)
            self.assertIn("python-coverage", env["PYTHONPATH"])
            self.assertEqual(len(calls), 3)
            self.assertIn(
                "installing it into this run's temporary directory", output.getvalue()
            )

    def test_reports_python_coverage_install_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            calls = []

            def fake_run(command, **_kwargs):
                calls.append(command)
                return subprocess.CompletedProcess(
                    command, 1, "", "Could not reach the package index"
                )

            with patch("report_test_coverage.run", side_effect=fake_run):
                _env, error = ensure_python_coverage(root / "temp", root)

            self.assertIn("Could not install Python coverage.py", error)
            self.assertEqual(len(calls), 2)

    def test_installs_missing_pytest_into_temporary_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            env = {"PYTHONPATH": "/existing/python-path"}
            calls = []

            def fake_run(command, *, cwd, env=None, **_kwargs):
                calls.append((command, env))
                if command[1:3] == ["-m", "pip"]:
                    self.assertIn("--target", command)
                    self.assertEqual(command[-1], "pytest")
                    return subprocess.CompletedProcess(command, 0, "", "")
                if env and "python-pytest" in env.get("PYTHONPATH", ""):
                    return subprocess.CompletedProcess(command, 0, "pytest 9.0.0", "")
                return subprocess.CompletedProcess(
                    command, 1, "", "No module named pytest"
                )

            output = io.StringIO()
            with (
                patch("report_test_coverage.run", side_effect=fake_run),
                redirect_stderr(output),
            ):
                error = ensure_python_pytest(root / "temp", root, env)

            self.assertIsNone(error)
            self.assertIn("python-pytest", env["PYTHONPATH"])
            self.assertIn("/existing/python-path", env["PYTHONPATH"])
            self.assertEqual(len(calls), 3)
            self.assertIn(
                "installing it into this run's temporary directory", output.getvalue()
            )

    def test_reports_pytest_install_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            calls = []

            def fake_run(command, **_kwargs):
                calls.append(command)
                return subprocess.CompletedProcess(
                    command, 1, "", "Could not reach package index"
                )

            with patch("report_test_coverage.run", side_effect=fake_run):
                error = ensure_python_pytest(root / "temp", root, {})

            self.assertIn("Could not install pytest", error)
            self.assertEqual(len(calls), 2)

    def test_maps_python_coverage_from_temporary_wheel_to_workspace_module(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            module = Module(
                "pyzarlib",
                "Python",
                root / "bindings/pyzarlib/python/pyzarlib/cli.py",
                "lines",
            )

            parse_coverage_py(
                {
                    "files": {
                        "/tmp/python-packages/pyzarlib/cli.py": {
                            "summary": {"covered_lines": 5, "num_statements": 8}
                        }
                    }
                },
                [module],
                root / "bindings/pyzarlib",
            )

            self.assertEqual((module.covered, module.total), (5, 8))

    def test_parses_go_profile_using_declared_module_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            package = root / "bindings/gozarlib"
            package.mkdir(parents=True)
            (package / "go.mod").write_text(
                "module example.test/zar\n", encoding="utf-8"
            )
            source = package / "file.go"
            source.touch()
            module = Module("gozarlib", "Go", source, "statements")

            parse_go_profile(
                "mode: set\nexample.test/zar/file.go:1.1,3.2 4 1\n",
                [module],
                root,
            )

            self.assertEqual((module.covered, module.total), (4, 4))

    def test_parses_cobertura_against_explicit_source_root(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "ZarLibrary.cs"
            report = root / "coverage.xml"
            report.write_text(
                '<coverage><packages><package><classes><class filename="ZarLibrary.cs">'
                '<lines><line number="1" hits="1"/><line number="2" hits="0"/></lines>'
                '</class><class filename="ZarLibrary.cs">'
                '<lines><line number="2" hits="1"/><line number="3" hits="0"/></lines>'
                "</class></classes></package></packages></coverage>",
                encoding="utf-8",
            )
            module = Module("ZarLib", "C#", source, "lines")

            parse_cobertura(report, [module], "C#", root)

            self.assertEqual((module.covered, module.total), (2, 3))

    def test_parses_jacoco_sourcefile_line_counters(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            package = root / "src/main/java/org/zar"
            package.mkdir(parents=True)
            source = package / "Archive.java"
            report = root / "jacoco.xml"
            report.write_text(
                '<report><package name="org/zar"><sourcefile name="Archive.java">'
                '<counter type="LINE" missed="3" covered="7"/>'
                "</sourcefile></package></report>",
                encoding="utf-8",
            )
            module = Module("jzarlib", "Java", source, "lines")

            parse_jacoco(report, [module], root)

            self.assertEqual((module.covered, module.total), (7, 10))

    def test_java_collector_uses_fresh_data_and_rejects_stale_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            modules = []
            for artifact in ("jzarlib-ffm", "jzarlib-jni"):
                package = root / "bindings" / artifact
                report = package / "target/site/jacoco/jacoco.xml"
                report.parent.mkdir(parents=True)
                report.write_text("<report/>", encoding="utf-8")
                modules.append(
                    Module(artifact, "Java", package / "src/main/java/A.java", "lines")
                )

            def fake_run(command, *, cwd, **_kwargs):
                if command[0] == "mvn":
                    self.assertFalse((cwd / "target/site/jacoco/jacoco.xml").exists())
                    data_file = root / f"{cwd.name}-jacoco.exec"
                    self.assertIn(f"-Djacoco.destFile={data_file}", command)
                    self.assertIn(f"-Djacoco.dataFile={data_file}", command)
                    self.assertFalse(
                        any(arg.startswith("-DargLine=") for arg in command)
                    )
                return subprocess.CompletedProcess(command, 0, "", "")

            with (
                patch("report_test_coverage.shutil.which", return_value="/usr/bin/mvn"),
                patch("report_test_coverage.ensure_czarlib", return_value=None),
                patch("report_test_coverage.run", side_effect=fake_run),
            ):
                collect_java(modules, root, root)
            for module in modules:
                self.assertEqual(module.status, "Unavailable")
                self.assertIn("JaCoCo did not produce", module.detail)

    def test_dotnet_collector_ignores_failed_sources_before_testing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            project = root / "bindings/csharpzarlib/ZarLib.Tests/ZarLib.Tests.csproj"
            project.parent.mkdir(parents=True)
            project.write_text(
                '<Project><ItemGroup><PackageReference Include="coverlet.collector" />'
                "</ItemGroup></Project>",
                encoding="utf-8",
            )
            module = Module(
                "ZarLib",
                "C#",
                root / "bindings/csharpzarlib/ZarLib/ZarLibrary.cs",
                "lines",
            )
            commands = []

            def fake_run(command, *, cwd, **_kwargs):
                commands.append(command)
                if command[1] == "test":
                    results = Path(command[command.index("--results-directory") + 1])
                    results.mkdir(parents=True)
                    (results / "coverage.cobertura.xml").write_text(
                        '<coverage><class filename="ZarLibrary.cs"><lines>'
                        '<line number="1" hits="1"/></lines></class></coverage>',
                        encoding="utf-8",
                    )
                return subprocess.CompletedProcess(command, 0, "", "")

            with (
                patch("report_test_coverage.shutil.which", return_value="dotnet"),
                patch("report_test_coverage.ensure_czarlib", return_value=None),
                patch("report_test_coverage.run", side_effect=fake_run),
            ):
                collect_dotnet([module], root, root)

            self.assertEqual(len(commands), 2)
            self.assertEqual(commands[0][1:3], ["restore", str(project)])
            self.assertIn("--ignore-failed-sources", commands[0])
            self.assertEqual(commands[1][1:3], ["test", str(project)])
            self.assertIn("--no-restore", commands[1])
            self.assertEqual(
                (module.status, module.covered, module.total), ("Measured", 1, 1)
            )

    def test_dotnet_collector_reports_restore_failure_without_running_tests(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            project = root / "bindings/csharpzarlib/ZarLib.Tests/ZarLib.Tests.csproj"
            project.parent.mkdir(parents=True)
            project.write_text(
                '<Project><ItemGroup><PackageReference Include="coverlet.collector" />'
                "</ItemGroup></Project>",
                encoding="utf-8",
            )
            module = Module(
                "ZarLib",
                "C#",
                root / "bindings/csharpzarlib/ZarLib/ZarLibrary.cs",
                "lines",
            )
            commands = []

            def fake_run(command, *, cwd, **_kwargs):
                commands.append(command)
                return subprocess.CompletedProcess(
                    command, 1, "", "error NU1301: source unavailable"
                )

            with (
                patch("report_test_coverage.shutil.which", return_value="dotnet"),
                patch("report_test_coverage.ensure_czarlib", return_value=None),
                patch("report_test_coverage.run", side_effect=fake_run),
            ):
                collect_dotnet([module], root, root)

            self.assertEqual(len(commands), 1)
            self.assertEqual(module.status, "Unavailable")
            self.assertIn("error NU1301: source unavailable", module.detail)

    def test_parses_node_percentage_without_fabricated_line_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            module = Module("wasizarlib-node", "JavaScript", root / "index.js", "lines")

            parse_node_coverage(
                "ℹ index.js | 87.50 | 50.00 | 100.00\n",
                [module],
                root,
            )

            self.assertEqual(module.percent, 87.5)
            self.assertIsNone(module.covered)
            self.assertIsNone(module.total)

    def test_collector_failures_are_reported_without_aborting(self):
        module = Module("core", "Rust", Path("src/lib.rs"), "lines")

        def fail(_modules, _arg):
            raise OSError("collector unavailable")

        collect_safely([module], ("Rust",), fail, None)

        self.assertEqual(module.status, "Unavailable")
        self.assertIn("collector unavailable", module.detail)

    def test_command_failures_keep_a_bounded_diagnostic(self):
        result = subprocess.CompletedProcess(
            ["test"],
            1,
            "",
            "link command " + ("-Lunused " * 100) + "error: missing native library",
        )

        message = command_failure(result)

        self.assertIn("error: missing native library", message)
        self.assertLess(len(message), 400)
        test_failure = command_failure(
            subprocess.CompletedProcess(
                ["pytest"],
                1,
                "FAILED tests/test_cli.py::test_failure - AssertionError: wrong result",
                "",
            )
        )
        self.assertIn("tests/test_cli.py::test_failure", test_failure)

    def test_run_reports_current_command_and_exit_status(self):
        output = io.StringIO()
        completed = subprocess.CompletedProcess(["echo", "coverage"], 0, "", "")
        with (
            patch("report_test_coverage.subprocess.run", return_value=completed),
            redirect_stderr(output),
        ):
            result = run(["echo", "coverage"], cwd=Path("."))

        self.assertIs(result, completed)
        self.assertIn("Running: echo coverage", output.getvalue())
        self.assertIn("Finished with exit code 0", output.getvalue())

    def test_run_streams_and_captures_long_running_command_output(self):
        output = io.StringIO()
        with redirect_stderr(output):
            result = run(
                [sys.executable, "-c", "print('coverage build progress')"],
                cwd=Path("."),
                stream_output=True,
            )

        self.assertEqual(result.returncode, 0)
        self.assertIn("coverage build progress", result.stdout)
        self.assertIn("coverage build progress", output.getvalue())

    def test_run_replaces_unrepresentable_subprocess_output(self):
        for stream_output in (False, True):
            with self.subTest(stream_output=stream_output):
                result = run(
                    [
                        sys.executable,
                        "-c",
                        "import sys; sys.stdout.buffer.write(bytes([0x8d]))",
                    ],
                    cwd=Path("."),
                    stream_output=stream_output,
                )

                self.assertEqual(result.returncode, 0)
                self.assertEqual(result.stdout, "\ufffd")

    def test_rust_report_retains_partial_coverage_when_tests_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "crate/src/lib.rs"
            temp = root / "temp"
            temp.mkdir()
            measured = Module("core", "Rust", source, "lines")
            uncovered = Module("core", "Rust", root / "crate/src/unused.rs", "lines")

            def fake_run(command, **_kwargs):
                if "report" in command:
                    report_path = Path(command[command.index("--output-path") + 1])
                    report_path.write_text(
                        json.dumps(
                            {
                                "data": [
                                    {
                                        "files": [
                                            {
                                                "filename": str(source),
                                                "summary": {
                                                    "lines": {"covered": 3, "count": 4}
                                                },
                                            }
                                        ]
                                    }
                                ]
                            }
                        ),
                        encoding="utf-8",
                    )
                    return subprocess.CompletedProcess(command, 0, "", "")
                return subprocess.CompletedProcess(
                    command, 101, "", "error: test failed"
                )

            with (
                patch(
                    "report_test_coverage.shutil.which",
                    return_value="/usr/bin/cargo-llvm-cov",
                ),
                patch("report_test_coverage.run", side_effect=fake_run),
            ):
                collect_rust([measured, uncovered], temp, root)

            self.assertEqual(measured.status, "Measured")
            self.assertIn("Rust workspace tests failed", measured.detail)
            self.assertEqual(uncovered.status, "Unavailable")
            self.assertIn("Rust workspace tests failed", uncovered.detail)

    def test_markdown_reports_package_and_module_results(self):
        module = Module(
            "core", "Rust", Path("src/lib.rs"), "lines", 3, 4, status="Measured"
        )

        report = markdown([module], date(2026, 1, 2))

        self.assertIn("Generated: 2026-01-02", report)
        self.assertIn(
            "| core | **Package total** | Rust | 3/4 | 75.00% | Measured.", report
        )
        self.assertIn("| core | src/lib.rs | Rust | 3/4 | 75.00% | Measured.", report)

    def test_main_writes_report_and_returns_nonzero_for_unmeasured_modules(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / "report.md"
            module = Module("core", "Rust", root / "src/lib.rs", "lines")
            with (
                patch("report_test_coverage.workspace_packages", return_value=[]),
                patch("report_test_coverage.discover_modules", return_value=[module]),
                patch(
                    "report_test_coverage.collect_rust",
                    side_effect=OSError("test setup failed"),
                ),
            ):
                progress = io.StringIO()
                with redirect_stderr(progress):
                    result = main(["--output", str(output)], root=root)

            self.assertEqual(result, 1)
            self.assertIn("[1/11] Discovering workspace packages", progress.getvalue())
            self.assertIn("[2/11] Collecting Rust coverage", progress.getvalue())
            self.assertIn("[11/11] Writing Markdown report", progress.getvalue())
            report = output.read_text(encoding="utf-8")
            self.assertIn("test setup failed", report)
            self.assertIn("| core | src/lib.rs | Rust |", report)


if __name__ == "__main__":
    unittest.main()
