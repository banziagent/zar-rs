import importlib.util
import configparser
import json
import os
import platform
import plistlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import textwrap
import types
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest import mock

import run_packaging


def workflow_step(workflow, name):
    text = (run_packaging.ROOT / ".github/workflows" / workflow).read_text(encoding="utf-8")
    step = text.split(f"      - name: {name}\n", 1)[1].split("\n      - name:", 1)[0]
    return textwrap.dedent(step.split("\n        run: |\n", 1)[1])


class FileManagerContextTests(unittest.TestCase):
    def test_windows_convert_action_applies_only_to_supported_file_extensions(self):
        installer = (
            run_packaging.ROOT / "packaging/windows/zar-rs.iss"
        ).read_text(encoding="utf-8")
        filter_line = next(
            line for line in installer.splitlines()
            if line.startswith("#define ConvertToZarAppliesTo ")
        )
        self.assertIn("System.FileExtension:=.zip", filter_line)
        self.assertNotIn("System.ItemType:=directory", filter_line)

    def test_context_dispatch_preserves_selection_and_reports_failure(self):
        helper = run_packaging.ROOT / "packaging/context-action.sh"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            fake = root / "fake"
            fake.write_text(
                "#!/bin/sh\n"
                "for arg do last=$arg; done\n"
                "printf '%s\\n' \"$@\" > \"$TEST_LOG/$(basename \"$last\").log\"\n"
                "case \"$last\" in *failure*) exit 7;; esac\n",
                encoding="utf-8",
            )
            fake.chmod(0o755)
            uname = root / "uname"
            uname.write_text("#!/bin/sh\necho Linux\n", encoding="utf-8")
            uname.chmod(0o755)
            env = os.environ | {
                "TEST_LOG": str(root),
                "PATH": f"{root}:{os.environ['PATH']}",
            }
            paths = ["/tmp/first file.zar", "/tmp/Grüße.zar"]
            subprocess.run(
                ["sh", str(helper), str(fake), str(fake), "create", *paths],
                env=env, check=True,
            )
            self.assertEqual(
                (root / "Grüße.zar.log").read_text().splitlines(),
                ["--context", "create", "--", *paths],
            )
            for action in ("open", "extract-here", "extract-to", "extract-to-folder",
                           "test", "convert-to-zar", "mount"):
                with self.subTest(action=action):
                    subprocess.run(
                        ["sh", str(helper), str(fake), str(fake), action, *paths],
                        env=env, check=True,
                    )
                    for path in paths:
                        expected = (["--ask", "--", path] if action == "mount"
                                    else ["--context", action, "--", path])
                        self.assertEqual(
                            (root / f"{Path(path).name}.log").read_text().splitlines(),
                            expected,
                        )
            failed = subprocess.run(
                ["sh", str(helper), str(fake), str(fake), "open",
                 "/tmp/failure.zar", paths[0]],
                env=env, capture_output=True,
            )
            self.assertNotEqual(failed.returncode, 0)
            self.assertNotEqual(
                subprocess.run(["sh", str(helper), str(fake), str(fake), "open"],
                               capture_output=True).returncode, 0
            )

    def test_macos_mount_context_launches_unsandboxed_app_helper(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            tools = root / "tools"
            tools.mkdir()
            mountpoint = root / "mount"
            mountpoint.mkdir()
            zarmount = tools / "zarmount"
            fake_uname = tools / "uname"
            fake_uname.write_text("#!/bin/sh\necho Darwin\n", encoding="utf-8")
            fake_uname.chmod(0o755)
            fake_osascript = tools / "osascript"
            fake_osascript.write_text(
                "#!/bin/sh\n"
                "case \"$*\" in *'choose folder'*) printf '%s\\n' \"$TEST_MOUNTPOINT\";; esac\n",
                encoding="utf-8",
            )
            fake_osascript.chmod(0o755)
            fake_open = tools / "open"
            zarmount.write_text(
                "#!/bin/sh\nexit 0\n",
                encoding="utf-8",
            )
            zarmount.chmod(0o755)
            fake_open.write_text(
                "#!/bin/sh\n"
                "if [ \"$1\" = -n ]; then\n"
                "  printf '%s\\n' \"$@\" > \"$TEST_LOG/launcher.args\"\n"
                "  for arg do\n"
                "    case \"$arg\" in *.pid) printf '%s\\n' \"$PPID\" > \"$arg\";; esac\n"
                "  done\n"
                "fi\n",
                encoding="utf-8",
            )
            fake_open.chmod(0o755)
            env = os.environ | {
                "PATH": f"{tools}:{os.environ['PATH']}",
                "TEST_LOG": str(root),
                "TEST_MOUNTPOINT": str(mountpoint),
                "TMPDIR": str(root),
                "ZARG_APP": str(root / "Zarg.app"),
            }
            subprocess.run(
                [
                    "sh",
                    str(run_packaging.ROOT / "packaging/context-action.sh"),
                    str(zarmount),
                    str(zarmount),
                    "mount",
                    "/tmp/archive with spaces.zar",
                ],
                env=env,
                check=True,
            )
            launcher_args = (root / "launcher.args").read_text().splitlines()
            self.assertEqual(
                launcher_args[:5],
                ["-n", "-g", "-j", "-a", str(root / "Zarg.app")],
            )
            self.assertEqual(
                launcher_args[5:10],
                ["--args", "--mount-helper", str(zarmount),
                 "/tmp/archive with spaces.zar", str(mountpoint)],
            )
            self.assertTrue(launcher_args[10].startswith(str(root / "zarmount-context.")))
            self.assertEqual(launcher_args[11], f"{launcher_args[10]}.pid")

    def test_nautilus_uses_complete_selection_from_environment(self):
        source = run_packaging.ROOT / "packaging/linux/nautilus-script.sh"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name in ("zarg", "zarmount"):
                program = root / name
                program.write_text(
                    "#!/bin/sh\n"
                    "for arg do last=$arg; done\n"
                    "printf '%s\\n' \"$@\" > \"$TEST_LOG/$(basename \"$last\").log\"\n",
                    encoding="utf-8",
                )
                program.chmod(0o755)
            helper = root / "zarg-context"
            shutil.copyfile(run_packaging.ROOT / "packaging/context-action.sh", helper)
            helper.chmod(0o755)
            action = root / "ZAR - Create Archive..."
            action.symlink_to(source)
            paths = ["/tmp/first file", "/tmp/Grüße folder"]
            env = os.environ | {
                "PATH": f"{root}:{os.environ['PATH']}",
                "TEST_LOG": str(root),
                "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS": "\n".join(paths),
            }
            subprocess.run(["sh", str(action)], env=env, check=True)
            self.assertEqual(
                (root / "Grüße folder.log").read_text().splitlines(),
                ["--context", "create", "--", *paths],
            )

    @unittest.skipUnless(shutil.which("dpkg-deb"), "requires dpkg-deb")
    def test_deb_contains_context_menus_and_dispatcher(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binaries = root / "bin"
            binaries.mkdir()
            for name in ("zarg", "zarc", "zarmount"):
                (binaries / name).symlink_to("/usr/bin/true")
            subprocess.run(
                ["bash", str(run_packaging.ROOT / "packaging/linux/build-packages.sh"), "deb"],
                env=os.environ | {
                    "SKIP_BUILD": "1",
                    "BIN_DIR": str(binaries),
                    "DIST_DIR": str(root / "dist"),
                    "SOURCE_DATE_EPOCH": "1",
                },
                check=True, capture_output=True,
            )
            package = next((root / "dist").glob("*.deb"))
            manifest = (run_packaging.ROOT / "Cargo.toml").read_text(encoding="utf-8")
            package_metadata = manifest.split("[workspace.package]", 1)[1].split(
                "\n[", 1
            )[0]
            version = next(
                line.split('"')[1]
                for line in package_metadata.splitlines()
                if line.startswith("version = ")
            )
            self.assertEqual(package.name, f"zar-rs_{version}_amd64.deb")
            extracted = root / "extracted"
            subprocess.run(["dpkg-deb", "-x", str(package), str(extracted)], check=True)
            self.assertTrue(os.access(extracted / "usr/bin/zarg-context", os.X_OK))
            limit_helper = extracted / "usr/libexec/zar-rs/zar-rs-limit-nofile"
            self.assertTrue(os.access(limit_helper, os.X_OK))
            control = root / "control"
            subprocess.run(["dpkg-deb", "-e", str(package), str(control)], check=True)
            postinst = (control / "postinst").read_text(encoding="utf-8")
            self.assertIn("/usr/libexec/zar-rs/zar-rs-limit-nofile", postinst)
            for name in ("files", "archives", "zar", "convert"):
                self.assertTrue(
                    (extracted / f"usr/share/kio/servicemenus/zarg-{name}.desktop").is_file()
                )
            for title in ("Extract to archive folder", "Test Archive"):
                self.assertTrue(
                    (extracted / f"usr/share/nautilus/scripts/ZAR - {title}").is_symlink()
                )
            self.assertFalse(
                (extracted / "usr/share/nautilus/scripts/ZAR - Convert to ZAR").exists()
            )
            self.assertTrue(
                (extracted / "usr/share/nautilus-python/extensions/zar_rs_convert.py").is_file()
            )

    def test_nautilus_convert_menu_filters_folders_and_dispatches_files(self):
        class FakeMenuItem:
            def __init__(self, **kwargs):
                self.kwargs = kwargs

            def connect(self, _signal, callback, paths):
                self.callback = callback
                self.paths = paths

        class FakeFile:
            def __init__(self, path, is_directory=False):
                self.path = path
                self.directory = is_directory

            def is_directory(self):
                return self.directory

            def get_location(self):
                return self

            def get_path(self):
                return self.path

        fake_gi = types.ModuleType("gi")
        fake_gi.require_version = lambda *_args: None
        fake_repository = types.ModuleType("gi.repository")
        fake_repository.GObject = type(
            "GObjectModule", (), {"GObject": type("GObject", (), {})}
        )
        fake_repository.Nautilus = type(
            "NautilusModule",
            (),
            {"MenuProvider": type("MenuProvider", (), {}), "MenuItem": FakeMenuItem},
        )
        spec = importlib.util.spec_from_file_location(
            "nautilus_convert_extension",
            run_packaging.ROOT / "packaging/linux/nautilus-convert-extension.py",
        )
        module = importlib.util.module_from_spec(spec)
        with mock.patch.dict(
            sys.modules, {"gi": fake_gi, "gi.repository": fake_repository}
        ):
            spec.loader.exec_module(module)

        provider = module.ConvertToZarMenuProvider()
        self.assertEqual(provider.get_file_items([FakeFile("/tmp/folder", True)]), [])
        self.assertEqual(provider.get_file_items([FakeFile("/tmp/readme.txt")]), [])
        items = provider.get_file_items(
            [FakeFile("/tmp/archive.ZIP"), FakeFile("/tmp/backup.tar.gz")]
        )
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0].kwargs["label"], "Convert to ZAR")
        with mock.patch.object(module.subprocess, "Popen") as popen:
            items[0].callback(None, items[0].paths)
        popen.assert_called_once_with(
            [
                "zarg",
                "--context",
                "convert-to-zar",
                "--",
                "/tmp/archive.ZIP",
                "/tmp/backup.tar.gz",
            ],
            start_new_session=True,
        )

    def test_thunar_upgrades_unmodified_actions_without_replacing_custom_commands(self):
        source = run_packaging.ROOT / "packaging/linux/install-thunar-actions.py"
        spec = importlib.util.spec_from_file_location("thunar_actions", source)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        template = run_packaging.ROOT / "packaging/linux/thunar-uca.xml"
        incoming = ET.parse(template).getroot()
        existing = ET.fromstring(
            "<actions>"
            "<action><unique-id>2026061004</unique-id>"
            "<command>zarg --context open -- %F</command><patterns>*.zar</patterns></action>"
            "<action><unique-id>2026061005</unique-id>"
            "<command>my-custom-command %F</command><patterns>*.zar</patterns></action>"
            "</actions>"
        )
        module.merge_actions(existing, incoming)
        actions = {a.findtext("unique-id"): a for a in existing.findall("action")}
        self.assertEqual(actions["2026061004"].findtext("command"),
                         "zarg-context zarg zarmount open %F")
        self.assertIn("*.zip", actions["2026061004"].findtext("patterns"))
        self.assertEqual(actions["2026061005"].findtext("command"), "my-custom-command %F")
        self.assertEqual(actions["2026061005"].findtext("patterns"), "*.zar")
        self.assertIn("2026061011", actions)
        self.assertIn("2026061012", actions)
        self.assertNotIn("2026061010", actions)
        module.merge_actions(existing, ET.parse(template).getroot())
        self.assertEqual(len(existing.findall("action")), len(actions))

    def test_dolphin_actions_have_windows_selection_scope(self):
        directory = run_packaging.ROOT / "packaging/linux"
        files = {}
        for name in ("files", "archives", "zar", "convert"):
            parser = configparser.ConfigParser(interpolation=None)
            parser.read(directory / f"dolphin-{name}.desktop", encoding="utf-8")
            files[name] = parser
            self.assertEqual(parser["Desktop Entry"]["X-KDE-Submenu"], "ZAR")
        self.assertEqual(files["files"]["Desktop Entry"]["Actions"], "createArchive;")
        self.assertIn("application/zip;", files["archives"]["Desktop Entry"]["MimeType"])
        self.assertEqual(files["zar"]["Desktop Entry"]["MimeType"], "application/x-zar;")
        self.assertNotIn("application/x-zar;", files["convert"]["Desktop Entry"]["MimeType"])
        self.assertNotIn("inode/directory;", files["convert"]["Desktop Entry"]["MimeType"])
        for parser in files.values():
            for section in parser.sections():
                if section.startswith("Desktop Action "):
                    self.assertTrue(parser[section]["Exec"].startswith("zarg-context "))
                    self.assertTrue(parser[section]["Exec"].endswith(" %F"))

    def test_macos_workflows_include_all_actions(self):
        script = (run_packaging.ROOT / "packaging/macos/build-packages.sh").read_text()
        function = "make_services() {\n" + script.split("make_services() {\n", 1)[1].split(
            "\n}\n\nbuild_dmg()", 1
        )[0] + "\n}\nmake_services\n"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            tools = root / "tools"
            tools.mkdir()
            (tools / "plutil").symlink_to("/usr/bin/true")
            uuidgen = tools / "uuidgen"
            uuidgen.write_text(
                "#!/bin/sh\n"
                "printf '%s\\n' 00000000-0000-4000-8000-000000000001\n",
                encoding="utf-8",
            )
            uuidgen.chmod(0o755)
            subprocess.run(
                ["bash", "-e", "-c", function],
                env=os.environ | {"WORK": str(root), "PATH": f"{tools}:{os.environ['PATH']}"},
                check=True,
            )
            services = root / "Services"
            expected = {
                "Open Archive": ("open", "public.item"),
                "Extract here": ("extract-here", "public.item"),
                "Extract to...": ("extract-to", "public.item"),
                "Extract to archive folder": ("extract-to-folder", "public.item"),
                "Test Archive": ("test", "public.item"),
                "Create Archive...": ("create", "public.item"),
                "Convert to ZAR": ("convert-to-zar", "public.archive"),
                "Mount Archive": ("mount", "io.github.brmmm3.zar-archive"),
            }
            self.assertEqual(len(list(services.glob("*.workflow"))), len(expected))
            for title, (action, file_type) in expected.items():
                bundle = services / f"ZAR - {title}.workflow/Contents"
                with (bundle / "Info.plist").open("rb") as file:
                    info = plistlib.load(file)
                self.assertEqual(info["NSServices"][0]["NSMenuItem"]["default"], f"ZAR/{title}")
                self.assertEqual(info["NSServices"][0]["NSSendFileTypes"], [file_type])
                self.assertNotIn("NSSendTypes", info["NSServices"][0])
                self.assertEqual(
                    info["NSServices"][0]["NSRequiredContext"]["NSApplicationIdentifier"],
                    "com.apple.finder",
                )
                with (bundle / "document.wflow").open("rb") as file:
                    workflow = plistlib.load(file)
                action_data = workflow["actions"][0]["action"]
                self.assertEqual(action_data["BundleIdentifier"], "com.apple.RunShellScript")
                self.assertEqual(
                    action_data["AMAccepts"]["Types"],
                    ["com.apple.cocoa.path"],
                )
                self.assertEqual(
                    action_data["AMProvides"]["Types"],
                    ["com.apple.cocoa.path"],
                )
                self.assertEqual(action_data["ActionParameters"]["inputMethod"], 1)
                self.assertEqual(
                    action_data["ActionBundlePath"],
                    "/System/Library/Automator/Run Shell Script.action",
                )
                self.assertEqual(
                    workflow["workflowMetaData"]["workflowTypeIdentifier"],
                    "com.apple.Automator.servicesMenu",
                )
                self.assertEqual(
                    workflow["workflowMetaData"]["serviceInputTypeIdentifier"],
                    "com.apple.Automator.fileSystemObject",
                )
                self.assertEqual(workflow["workflowMetaData"]["serviceProcessesInput"], 0)
                command = action_data["ActionParameters"]["COMMAND_STRING"]
                self.assertIn('export ZARG_APP="/Applications/Zarg.app";', command)
                self.assertIn("/Contents/Resources/zarg-context", command)
                self.assertIn("/Contents/Resources/zarmount", command)
                self.assertIn(f" {action} ", command)

    @unittest.skipUnless(shutil.which("bash"), "requires bash")
    def test_macos_packaging_requires_all_four_binaries(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binaries = root / "bin"
            binaries.mkdir()
            for name in ("zarc", "zarg", "zarmcp"):
                binary = binaries / name
                binary.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
                binary.chmod(0o755)
            result = subprocess.run(
                [
                    "bash",
                    str(run_packaging.ROOT / "packaging/macos/build-packages.sh"),
                    "dmg",
                ],
                env=os.environ
                | {
                    "BIN_DIR": str(binaries),
                    "DIST_DIR": str(root / "dist"),
                    "SKIP_BUILD": "1",
                    "SOURCE_DATE_EPOCH": "1",
                },
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(f"missing {binaries / 'zarmount'}", result.stderr)

    def test_macos_bundle_routes_zar_open_events_to_zarg(self):
        with (run_packaging.ROOT / "packaging/macos/Info.plist").open("rb") as file:
            info = plistlib.load(file)
        self.assertEqual(info["CFBundleExecutable"], "zarg-launcher")
        document_type = info["CFBundleDocumentTypes"][0]
        self.assertEqual(document_type["CFBundleTypeExtensions"], ["zar"])
        self.assertEqual(document_type["LSItemContentTypes"], ["io.github.brmmm3.zar-archive"])

        launcher = (
            run_packaging.ROOT / "packaging/macos/zarg-launcher.swift"
        ).read_text(encoding="utf-8")
        self.assertIn("openFiles filenames: [String]", launcher)
        self.assertIn('appendingPathComponent("Contents/MacOS/zarg")', launcher)

    @unittest.skipUnless(
        platform.system() == "Darwin" and shutil.which("swiftc"),
        "requires macOS and swiftc",
    )
    def test_macos_launcher_mount_mode_runs_zarmount_without_starting_zarg(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            macos = root / "Zarg.app/Contents/MacOS"
            macos.mkdir(parents=True)
            launcher = macos / "zarg-launcher"
            subprocess.run(
                [
                    "swiftc",
                    "-parse-as-library",
                    "-framework",
                    "AppKit",
                    str(run_packaging.ROOT / "packaging/macos/zarg-launcher.swift"),
                    "-o",
                    str(launcher),
                ],
                check=True,
            )
            gui_marker = root / "gui-started"
            gui = macos / "zarg"
            gui.write_text('#!/bin/sh\ntouch "$TEST_GUI_MARKER"\n', encoding="utf-8")
            gui.chmod(0o755)
            zarmount = root / "zarmount"
            zarmount.write_text(
                "#!/bin/sh\nprintf '%s\\n' \"$@\"\necho 'test mount failure' >&2\nexit 1\n",
                encoding="utf-8",
            )
            zarmount.chmod(0o755)
            archive = root / "archive with spaces.zar"
            mountpoint = root / "mount folder"
            mountpoint.mkdir()
            log = root / "mount.log"
            log.touch()
            pid_file = root / "mount.pid"
            subprocess.run(
                [str(launcher), "-psn_0_123", "--mount-helper", str(zarmount),
                 str(archive), str(mountpoint), str(log), str(pid_file)],
                env=os.environ | {"TEST_GUI_MARKER": str(gui_marker)},
                check=True,
                timeout=10,
            )
            self.assertFalse(gui_marker.exists())
            self.assertGreater(int(pid_file.read_text()), 0)
            self.assertEqual(
                log.read_text().splitlines(),
                ["--", str(archive), str(mountpoint), "test mount failure"],
            )

    @unittest.skipUnless(
        platform.system() == "Darwin"
        and all(
            shutil.which(tool)
            for tool in ("swiftc", "sips", "iconutil", "codesign", "pkgbuild", "pkgutil")
        ),
        "requires macOS packaging tools",
    )
    def test_macos_pkg_installs_binaries_and_finder_mount_action(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binaries = root / "bin"
            binaries.mkdir()
            for name in ("zarg", "zarc", "zarmcp", "zarmount"):
                (binaries / name).symlink_to("/usr/bin/true")

            dist = root / "dist"
            subprocess.run(
                ["bash", str(run_packaging.ROOT / "packaging/macos/build-packages.sh"), "pkg"],
                env=os.environ
                | {
                    "BIN_DIR": str(binaries),
                    "DIST_DIR": str(dist),
                    "SKIP_BUILD": "1",
                    "SOURCE_DATE_EPOCH": "1",
                },
                check=True,
                capture_output=True,
            )

            expanded = root / "expanded"
            package = next(dist.glob("*.pkg"))
            subprocess.run(
                ["pkgutil", "--expand-full", str(package), str(expanded)],
                check=True,
                capture_output=True,
            )
            info_path = next(expanded.rglob("Zarg.app/Contents/Info.plist"))
            app = info_path.parents[1]
            self.assertEqual(app.parts[-2:], ("Applications", "Zarg.app"))
            self.assertEqual(
                plistlib.loads(info_path.read_bytes())["CFBundleExecutable"],
                "zarg-launcher",
            )
            launcher = app / "Contents/MacOS/zarg-launcher"
            self.assertTrue(launcher.is_file())
            self.assertTrue(os.access(launcher, os.X_OK))
            self.assertTrue((app / "Contents/MacOS/zarg").is_file())
            resources = app / "Contents/Resources"
            for name in ("zarc", "zarmcp", "zarmount"):
                self.assertTrue((resources / name).is_file())
            installed_tools = {
                path.name for path in expanded.rglob("*") if path.parent.name == "bin"
            }
            self.assertTrue({"zarc", "zarmcp", "zarmount"} <= installed_tools)
            postinstall = next(expanded.rglob("postinstall"))
            self.assertEqual(
                postinstall.read_text(encoding="utf-8"),
                (run_packaging.ROOT / "packaging/macos/postinstall").read_text(
                    encoding="utf-8"
                ),
            )
            self.assertTrue(os.access(postinstall, os.X_OK))
            mount_info = next(
                expanded.rglob("ZAR - Mount Archive.workflow/Contents/Info.plist")
            )
            with mount_info.open("rb") as file:
                service = plistlib.load(file)
            self.assertEqual(
                service["NSServices"][0]["NSSendFileTypes"],
                ["io.github.brmmm3.zar-archive"],
            )


class FileLimitInstallerTests(unittest.TestCase):
    def run_with_limits(self, script, soft, hard, *args, env=None):
        driver = r"""
ulimit() {
  case "$*" in
    "-S -n") printf '%s\n' "$TEST_SOFT" ;;
    "-H -n") printf '%s\n' "$TEST_HARD" ;;
    *) return 1 ;;
  esac
}
script=$1
shift
source "$script" "$@"
"""
        environment = (
            os.environ | (env or {}) | {"TEST_SOFT": str(soft), "TEST_HARD": str(hard)}
        )
        return subprocess.run(
            ["bash", "-c", driver, "bash", str(script), *map(str, args)],
            env=environment,
            check=True,
            capture_output=True,
            text=True,
        )

    @unittest.skipUnless(shutil.which("bash"), "requires bash")
    def test_linux_limit_helper_raises_only_lower_values(self):
        script = run_packaging.ROOT / "packaging/linux/zar-rs-limit-nofile"
        cases = (
            ("1024", "4096", "* soft nofile 65536\n* hard nofile 65536\n"),
            ("1024", "70000", "* soft nofile 65536\n* hard nofile 70000\n"),
            ("unlimited", "4096", "* soft nofile unlimited\n* hard nofile 65536\n"),
        )
        for soft, hard, expected in cases:
            with (
                self.subTest(soft=soft, hard=hard),
                tempfile.TemporaryDirectory() as temp,
            ):
                root = Path(temp)
                self.run_with_limits(script, soft, hard, root)
                config = root / "zar-rs.conf"
                self.assertEqual(config.read_text(encoding="utf-8"), expected)
                self.assertEqual(config.stat().st_mode & 0o777, 0o644)
                self.assertEqual(list(root.glob("zar-rs.conf.tmp.*")), [])

    @unittest.skipUnless(shutil.which("bash"), "requires bash")
    def test_linux_limit_helper_leaves_sufficient_limits_unchanged(self):
        script = run_packaging.ROOT / "packaging/linux/zar-rs-limit-nofile"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            result = self.run_with_limits(script, "70000", "70000", root)
            self.assertFalse((root / "zar-rs.conf").exists())
            self.assertEqual(result.stdout, "")

    def test_installer_hooks_include_limit_configuration(self):
        root = run_packaging.ROOT
        deb = (root / "packaging/linux/build-packages.sh").read_text(encoding="utf-8")
        self.assertIn('install -Dm755 "$HERE/zar-rs-limit-nofile"', deb)
        self.assertIn("/usr/libexec/zar-rs/zar-rs-limit-nofile\nfi", deb)
        rpm = (root / "packaging/linux/zar-rs.spec").read_text(encoding="utf-8")
        self.assertIn("%post\n/usr/libexec/zar-rs/zar-rs-limit-nofile\n", rpm)
        self.assertEqual(rpm.count("/usr/libexec/zar-rs/zar-rs-limit-nofile"), 2)
        arch = (root / "packaging/linux/arch/zar-rs.install").read_text(
            encoding="utf-8"
        )
        self.assertIn("post_install() {\n  /usr/lib/zar-rs/zar-rs-limit-nofile\n", arch)
        pkgbuild = (root / "packaging/linux/arch/PKGBUILD").read_text(encoding="utf-8")
        self.assertIn("packaging/linux/zar-rs-limit-nofile", pkgbuild)
        macos = (root / "packaging/macos/build-packages.sh").read_text(encoding="utf-8")
        self.assertIn('install -m755 "$ROOT/packaging/macos/postinstall"', macos)
        self.assertIn('pkgbuild --root "$root" --scripts "$scripts"', macos)

    def fake_sudo(self, root):
        tools = root / "tools"
        tools.mkdir()
        log = root / "sudo.log"
        sudo = tools / "sudo"
        sudo.write_text(
            '#!/bin/sh\nprintf \'%s\\n\' "$*" >> "$TEST_SUDO_LOG"\n',
            encoding="utf-8",
        )
        sudo.chmod(0o755)
        return log, {
            "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}",
            "TEST_SUDO_LOG": str(log),
        }

    @unittest.skipUnless(shutil.which("bash"), "requires bash")
    def test_macos_postinstall_writes_exact_plist_and_bootstraps(self):
        script = run_packaging.ROOT / "packaging/macos/postinstall"
        expected = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>limit.maxfiles</string>
  <key>ProgramArguments</key>
  <array>
    <string>launchctl</string>
    <string>limit</string>
    <string>maxfiles</string>
    <string>65536</string>
    <string>200000</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"""
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            log, env = self.fake_sudo(root)
            plist = root / "Launch Daemons" / "limit.maxfiles.plist"
            env["ZAR_RS_MAXFILES_PLIST"] = str(plist)
            self.run_with_limits(script, "1024", "4096", env=env)
            self.assertEqual(plist.read_text(encoding="utf-8"), expected)
            with plist.open("rb") as file:
                parsed = plistlib.load(file)
            self.assertEqual(parsed["Label"], "limit.maxfiles")
            self.assertEqual(
                parsed["ProgramArguments"],
                ["launchctl", "limit", "maxfiles", "65536", "200000"],
            )
            self.assertIs(parsed["RunAtLoad"], True)
            self.assertEqual(
                log.read_text(encoding="utf-8").splitlines(),
                [
                    f"chown root:wheel {plist}",
                    f"chmod 644 {plist}",
                    f"launchctl bootstrap system {plist}",
                ],
            )

    @unittest.skipUnless(shutil.which("bash"), "requires bash")
    def test_macos_postinstall_leaves_sufficient_limits_unchanged(self):
        script = run_packaging.ROOT / "packaging/macos/postinstall"
        for current in ("65536", "70000", "unlimited"):
            with self.subTest(current=current), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                log, env = self.fake_sudo(root)
                plist = root / "limit.maxfiles.plist"
                env["ZAR_RS_MAXFILES_PLIST"] = str(plist)
                result = self.run_with_limits(script, current, current, env=env)
                self.assertFalse(plist.exists())
                self.assertFalse(log.exists())
                self.assertEqual(result.stdout, "")


class PackagingDispatchTests(unittest.TestCase):
    @unittest.skipUnless(platform.system() == "Linux" and shutil.which("bash"), "requires Linux and bash")
    def test_unix_archives_include_linux_tools_by_target(self):
        package = workflow_step("ci.yml", "Package binaries (Unix)")
        for target, name, include_mount in (
            ("x86_64-unknown-linux-gnu", "linux-x86_64", True),
            ("x86_64-unknown-linux-musl", "linux-x86_64-static", True),
            ("x86_64-apple-darwin", "macos-x86_64", False),
        ):
            with self.subTest(target=target), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                for license_file in ("LICENSE-MIT", "LICENSE-APACHE"):
                    (root / license_file).write_text("test license", encoding="utf-8")
                font_licenses = root / "packaging/third-party-licenses/egui-default-fonts-0.38.0"
                font_licenses.mkdir(parents=True)
                (font_licenses / "README.md").write_text("test license", encoding="utf-8")
                binaries = root / "target" / target / "release"
                binaries.mkdir(parents=True)
                binaries_to_create = ["zarc", "zarg", "zcopy", "zarmcp"]
                if include_mount:
                    binaries_to_create.append("zarmount")
                for binary in binaries_to_create:
                    (binaries / binary).write_text(binary, encoding="utf-8")
                env = os.environ | {
                    "TARGET": target,
                    "PLATFORM": name,
                }
                subprocess.run(["bash", "-e", "-c", package], cwd=root, env=env, check=True)
                with tarfile.open(root / f"dist/zar-rs-{name}.tar.gz") as archive:
                    members = set(archive.getnames())
                self.assertEqual(f"zar-rs-{name}/zarmount" in members, include_mount)
                self.assertIn(f"zar-rs-{name}/zarmcp", members)

    @unittest.skipUnless(shutil.which("bash"), "requires bash")
    def test_macos_ci_archives_include_all_packaged_binaries(self):
        package = workflow_step("ci-macos.yml", "Package binaries")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name in ("LICENSE-MIT", "LICENSE-APACHE"):
                (root / name).write_text("test license", encoding="utf-8")
            font_licenses = root / "packaging/third-party-licenses/egui-default-fonts-0.38.0"
            font_licenses.mkdir(parents=True)
            (font_licenses / "README.md").write_text("test license", encoding="utf-8")
            binaries = root / "target/aarch64-apple-darwin/release"
            binaries.mkdir(parents=True)
            for name in ("zarc", "zarg", "zcopy", "zarmcp", "zarmount"):
                (binaries / name).write_text(name, encoding="utf-8")
            subprocess.run(
                ["bash", "-e", "-c", package],
                cwd=root,
                env=os.environ
                | {"TARGET": "aarch64-apple-darwin", "PLATFORM": "macos-aarch64"},
                check=True,
            )
            with tarfile.open(root / "dist/zar-rs-macos-aarch64.tar.gz") as archive:
                members = set(archive.getnames())
            for name in ("zarc", "zarg", "zarmcp", "zarmount"):
                self.assertIn(f"zar-rs-macos-aarch64/{name}", members)

    @unittest.skipUnless(platform.system() == "Linux" and shutil.which("bash"), "requires Linux and bash")
    def test_linux_packages_reuse_draft_release_binaries_only_when_required_files_exist(self):
        workflows = (
            ("packaging.yml", "Try draft release binaries for Linux packages", "zar-rs-linux-x86_64", "flatpak"),
            ("packaging.yml", "Try draft release binaries for Linux packages", "zar-rs-linux-x86_64", "deb"),
            ("packaging.yml", "Try draft release binaries for Linux packages", "zar-rs-linux-x86_64", "rpm"),
        )
        for workflow, step_name, archive_root, package_format in workflows:
            download = workflow_step(workflow, step_name)
            for include_all in (True, False):
                with self.subTest(workflow=workflow, format=package_format, include_all=include_all), tempfile.TemporaryDirectory() as temp:
                    root = Path(temp)
                    tools = root / "tools"
                    tools.mkdir()
                    gh = tools / "gh"
                    gh.write_text(
                        "#!/bin/sh\n"
                        "case \"$*\" in\n"
                        "  */releases/*/assets*) echo 22 ;;\n"
                        "  */releases*) echo 11 ;;\n"
                        "  *) exit 2 ;;\n"
                        "esac\n",
                        encoding="utf-8",
                    )
                    gh.chmod(0o755)
                    curl = tools / "curl"
                    curl.write_text(
                        "#!/bin/sh\n"
                        "while [ \"$#\" -gt 0 ]; do\n"
                        "  if [ \"$1\" = --output ]; then\n"
                        "    shift\n"
                        "    cp \"$TEST_ARCHIVE\" \"$1\"\n"
                        "    exit 0\n"
                        "  fi\n"
                        "  shift\n"
                        "done\n"
                        "exit 2\n",
                        encoding="utf-8",
                    )
                    curl.chmod(0o755)
                    source = root / archive_root
                    source.mkdir()
                    required_binaries = (
                        ("zarc", "zarg", "zarmount", "zarmcp")
                        if package_format == "flatpak"
                        else ("zarc", "zarg", "zarmount")
                    )
                    binaries = required_binaries if include_all else required_binaries[:-1]
                    for binary in binaries:
                        path = source / binary
                        path.write_text(binary, encoding="utf-8")
                        path.chmod(0o755)
                    archive = root / "release-binaries.tar.gz"
                    with tarfile.open(archive, "w:gz") as tar:
                        tar.add(source, arcname=archive_root)
                    output = root / "github-output"
                    github_env = root / "github-env"
                    env = os.environ | {
                        "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}",
                        "TEST_ARCHIVE": str(archive),
                        "GITHUB_OUTPUT": str(output),
                        "GITHUB_ENV": str(github_env),
                        "GH_TOKEN": "test-token",
                        "REPO": "example/example",
                        "RELEASE_TAG": "1.0.0",
                        "RELEASE_ID": "11",
                        "FORMAT": package_format,
                    }
                    subprocess.run(["bash", "-e", "-c", download], cwd=root, env=env, check=True)
                    self.assertIn(f"reused={str(include_all).lower()}", output.read_text())
                    if include_all:
                        if package_format == "flatpak":
                            self.assertIn(
                                f"FLATPAK_PREBUILT_DIR={root}/dist/reused/{archive_root}",
                                github_env.read_text(),
                            )
                        else:
                            self.assertIn(f"BIN_DIR={root}/dist/reused/{archive_root}", github_env.read_text())
                            self.assertIn("SKIP_BUILD=1", github_env.read_text())
                    else:
                        self.assertFalse(github_env.exists())

    def test_windows_installer_checks_draft_binaries_before_build_fallback(self):
        workflow = (run_packaging.ROOT / ".github/workflows/packaging.yml").read_text(
            encoding="utf-8"
        )
        draft = workflow_step("packaging.yml", "Try draft release Windows binaries")
        self.assertIn("gh api --paginate", draft)
        self.assertIn("curl.exe", draft)
        self.assertIn("zarc.exe", draft)
        self.assertIn("zarg.exe", draft)
        self.assertIn("zcopy.exe", draft)
        self.assertIn("has_zarmount=", draft)
        draft_index = workflow.index("- name: Try draft release Windows binaries")
        ci_index = workflow.index("- name: Download Windows binaries from successful same-commit CI run")
        build_index = workflow.index("- name: Build binaries")
        self.assertLess(draft_index, ci_index)
        self.assertLess(ci_index, build_index)
        build_step = workflow.split("- name: Build binaries\n", 1)[1].split(
            "\n      - name:", 1
        )[0]
        self.assertIn("steps.draft-binaries.outputs.reused != 'true'", build_step)

    @unittest.skipUnless(platform.system() == "Linux" and shutil.which("bash"), "requires Linux and bash")
    def test_flatpak_stages_prebuilt_binaries_and_cleans_them_up(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            prebuilt = root / "prebuilt"
            prebuilt.mkdir()
            for binary in ("zarc", "zarg", "zarmount", "zarmcp"):
                path = prebuilt / binary
                path.write_text(binary, encoding="utf-8")
                path.chmod(0o755)
            tools = root / "tools"
            tools.mkdir()
            builder = tools / "flatpak-builder"
            stage = run_packaging.ROOT / "packaging/linux/flatpak-binaries"
            builder.write_text(
                "#!/bin/sh\n"
                "for binary in zarc zarg zarmount zarmcp; do\n"
                "  [ -x \"$FLATPAK_STAGE_DIR/$binary\" ] || exit 2\n"
                "done\n",
                encoding="utf-8",
            )
            flatpak = tools / "flatpak"
            flatpak.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
            builder.chmod(0o755)
            flatpak.chmod(0o755)
            manifest = root / "manifest.yml"
            manifest.write_text("    CARGO_HOME: /run/build/zar-rs/cargo\n", encoding="utf-8")
            env = os.environ | {
                "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}",
                "DIST_DIR": str(root / "dist"),
                "SOURCE_DATE_EPOCH": "1700000000",
                "FLATPAK_MANIFEST": str(manifest),
                "FLATPAK_PREBUILT_DIR": str(prebuilt),
                "FLATPAK_STAGE_DIR": str(stage),
            }
            subprocess.run(
                ["bash", str(run_packaging.ROOT / "packaging/linux/build-packages.sh"), "flatpak"],
                cwd=run_packaging.ROOT,
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertFalse(stage.exists())
            flatpak_manifest = (
                run_packaging.ROOT / "packaging/linux/io.github.brmmm3.Zarg.yml"
            ).read_text(encoding="utf-8")
            self.assertIn("packaging/linux/flatpak-binaries/zarmcp", flatpak_manifest)
            self.assertIn("cargo build --release --locked -p zarlib-cli -p zarlib-gui -p zarmount -p zarmcp", flatpak_manifest)

    @unittest.skipUnless(platform.system() == "Linux" and shutil.which("bash"), "requires Linux and bash")
    def test_flatpak_state_is_on_custom_staging_filesystem(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / "io.github.brmmm3.Zarg.yml"
            original = (run_packaging.ROOT / "packaging/linux/io.github.brmmm3.Zarg.yml").read_text(
                encoding="utf-8"
            ).replace(
                "    CARGO_HOME: /run/build/zar-rs/cargo\n",
                "    CARGO_HOME: /run/build/zar-rs/cargo\n"
                '    RUSTFLAGS: "-C target-cpu=x86-64"\n',
            )
            manifest.write_text(original, encoding="utf-8")
            tools = root / "tools"
            tools.mkdir()
            builder = tools / "flatpak-builder"
            builder.write_text(
                "#!/bin/sh\n"
                "expected=--state-dir=$DIST_DIR/work/flatpak/state\n"
                "epoch=--override-source-date-epoch=$SOURCE_DATE_EPOCH\n"
                "found_state=0\nfound_epoch=0\n"
                "for arg do\n"
                "  [ \"$arg\" = \"$expected\" ] && found_state=1\n"
                "  [ \"$arg\" = \"$epoch\" ] && found_epoch=1\n"
                "  case \"$arg\" in *flatpak-manifest*)\n"
                "    case \"$arg\" in *.yml|*.yaml) ;; *) echo 'manifest must retain a YAML suffix' >&2; exit 2 ;; esac\n"
                "    grep -Fxq \"    SOURCE_DATE_EPOCH: \\\"$SOURCE_DATE_EPOCH\\\"\" \"$arg\" || exit 2\n"
                "    [ -z \"${REAL_BUILDER:-}\" ] || \"$REAL_BUILDER\" --show-manifest \"$arg\" >\"$PARSED_MANIFEST\" || exit 3\n"
                "  ;; esac\n"
                "done\n"
                "[ \"$found_state\" = 1 ] && [ \"$found_epoch\" = 1 ] || {\n"
                "  echo 'Flatpak build is missing state directory or source epoch' >&2\n"
                "  exit 1\n"
                "}\n"
                "exit \"${BUILDER_EXIT:-0}\"\n",
                encoding="utf-8",
            )
            flatpak = tools / "flatpak"
            flatpak.write_text("#!/bin/sh\nexit \"${BUNDLE_EXIT:-0}\"\n", encoding="utf-8")
            builder.chmod(0o755)
            flatpak.chmod(0o755)
            env = os.environ | {
                "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}",
                "DIST_DIR": str(root / "dist"),
                "SOURCE_DATE_EPOCH": "1700000000",
                "FLATPAK_MANIFEST": str(manifest),
                "REAL_BUILDER": shutil.which("flatpak-builder") or "",
                "PARSED_MANIFEST": str(root / "parsed.json"),
            }
            subprocess.run(
                ["bash", str(run_packaging.ROOT / "packaging/linux/build-packages.sh"), "flatpak"],
                cwd=run_packaging.ROOT,
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertEqual(list(root.glob(".flatpak-manifest.*")), [])
            self.assertEqual(manifest.read_text(encoding="utf-8"), original)
            if env["REAL_BUILDER"]:
                parsed = json.loads((root / "parsed.json").read_text(encoding="utf-8"))
                self.assertIn("env", parsed["build-options"], parsed)
                self.assertEqual(parsed["build-options"]["env"]["CARGO_HOME"], "/run/build/zar-rs/cargo")
                self.assertEqual(parsed["build-options"]["env"]["SOURCE_DATE_EPOCH"], "1700000000")
                self.assertEqual(parsed["build-options"]["env"]["RUSTFLAGS"], "-C target-cpu=x86-64")
            for variable, code in (("BUILDER_EXIT", 42), ("BUNDLE_EXIT", 43)):
                with self.subTest(failure=variable):
                    failed = subprocess.run(
                        ["bash", str(run_packaging.ROOT / "packaging/linux/build-packages.sh"), "flatpak"],
                        cwd=run_packaging.ROOT,
                        env=env | {variable: str(code)},
                        capture_output=True,
                        text=True,
                    )
                    self.assertEqual(failed.returncode, code, failed.stderr)
                    self.assertNotIn("unbound variable", failed.stderr)
                    self.assertEqual(list(root.glob(".flatpak-manifest.*")), [])

    def test_compiler_environment_uses_baseline_cpu_target(self):
        with (
            mock.patch.object(run_packaging.platform, "machine", return_value="x86_64"),
            mock.patch.object(run_packaging.platform, "system", return_value="Linux"),
        ):
            env = run_packaging.compiler_environment()
            self.assertEqual(env["RUSTFLAGS"], "-C target-cpu=x86-64")
            self.assertEqual(env["CFLAGS"], "-march=x86-64")
            self.assertEqual(env["CXXFLAGS"], "-march=x86-64")

    def test_packaging_environment_uses_commit_epoch_and_validates_override(self):
        with mock.patch.object(
            run_packaging.subprocess,
            "run",
            return_value=mock.Mock(stdout="1700000000\n"),
        ) as git:
            env = run_packaging.packaging_environment({"PATH": "/tools"})
        self.assertEqual(env["SOURCE_DATE_EPOCH"], "1700000000")
        git.assert_called_once_with(
            ["git", "-C", str(run_packaging.ROOT), "log", "-1", "--format=%ct", "HEAD"],
            check=True,
            capture_output=True,
            text=True,
        )

        with mock.patch.object(run_packaging.subprocess, "run") as git:
            env = run_packaging.packaging_environment(
                {"PATH": "/tools", "SOURCE_DATE_EPOCH": " 123456789 "}
            )
        self.assertEqual(env["SOURCE_DATE_EPOCH"], "123456789")
        git.assert_not_called()
        with self.assertRaisesRegex(
            run_packaging.PackagingFailure, "SOURCE_DATE_EPOCH"
        ):
            run_packaging.packaging_environment(
                {"PATH": "/tools", "SOURCE_DATE_EPOCH": "today"}
            )

    def test_packaging_workflows_set_epoch_from_checked_out_commit(self):
        text = (
            run_packaging.ROOT / ".github/workflows/packaging.yml"
        ).read_text(encoding="utf-8")
        self.assertEqual(text.count("- name: Set source epoch"), 2)
        self.assertEqual(text.count('epoch="$(git show -s --format=%ct HEAD)"'), 1)
        self.assertEqual(text.count("$epoch = git show -s --format=%ct HEAD"), 1)
        self.assertEqual(
            text.count('echo "SOURCE_DATE_EPOCH=$epoch" >> "$GITHUB_ENV"')
            + text.count('"SOURCE_DATE_EPOCH=$epoch" >> $env:GITHUB_ENV'),
            2,
        )

    def test_runs_only_the_current_operating_system_branch(self):
        cases = (
            ("Linux", "build_linux_packages"),
            ("Windows", "build_windows_installers"),
            ("Darwin", "build_macos_packages"),
        )
        for system, selected in cases:
            with self.subTest(system=system):
                with (
                    mock.patch.object(run_packaging, "build_linux_packages") as linux,
                    mock.patch.object(
                        run_packaging, "build_windows_installers"
                    ) as windows,
                    mock.patch.object(run_packaging, "build_macos_packages") as macos,
                ):
                    run_packaging.build_for_system(system)
                calls = {
                    "build_linux_packages": linux.call_count,
                    "build_windows_installers": windows.call_count,
                    "build_macos_packages": macos.call_count,
                }
                self.assertEqual(calls[selected], 1)
                self.assertEqual(sum(calls.values()), 1)

    def test_build_for_system_passes_only_selected_packages(self):
        cases = (
            ("Linux", ("rpm", "deb"), "build_linux_packages"),
            ("Darwin", ("pkg",), "build_macos_packages"),
            ("Windows", ("exe",), "build_windows_installers"),
        )
        for system, packages, builder_name in cases:
            with self.subTest(system=system):
                with (
                    mock.patch.object(run_packaging, "build_linux_packages") as linux,
                    mock.patch.object(
                        run_packaging, "build_windows_installers"
                    ) as windows,
                    mock.patch.object(run_packaging, "build_macos_packages") as macos,
                ):
                    run_packaging.build_for_system(system, packages)
                builders = {
                    "build_linux_packages": linux,
                    "build_windows_installers": windows,
                    "build_macos_packages": macos,
                }
                builder = builders[builder_name]
                if system == "Linux":
                    builder.assert_called_once_with(formats=packages)
                elif system == "Darwin":
                    builder.assert_called_once_with(formats=packages)
                else:
                    builder.assert_called_once_with()

    def test_main_accepts_package_arguments(self):
        with (
            mock.patch.object(run_packaging.platform, "system", return_value="Linux"),
            mock.patch.object(run_packaging, "build_linux_packages") as build,
        ):
            self.assertEqual(run_packaging.main(["deb", "appimage"]), 0)
        build.assert_called_once_with(formats=("deb", "appimage"))

    def test_build_linux_packages_forwards_only_selected_formats(self):
        formats = ("deb", "flatpak")
        with (
            mock.patch.object(run_packaging, "install_linux_tools", return_value={}) as install,
            mock.patch.object(run_packaging, "compiler_environment", return_value={}),
            mock.patch.object(run_packaging, "packaging_environment", return_value={}),
            mock.patch.object(run_packaging, "command") as command,
        ):
            run_packaging.build_linux_packages(formats=formats)
        install.assert_called_once_with(formats)
        self.assertEqual(command.call_args.args[0][-2:], list(formats))

    def test_linux_tool_setup_installs_only_selected_format_prerequisites(self):
        commands = []
        with (
            mock.patch.object(run_packaging, "require", return_value="/usr/bin/apt-get"),
            mock.patch.object(run_packaging, "linux_elevation", return_value=[]),
            mock.patch.object(run_packaging, "command", side_effect=commands.append),
        ):
            run_packaging.install_linux_tools(("deb",))
        self.assertEqual(
            commands,
            [
                ["/usr/bin/apt-get", "update"],
                ["/usr/bin/apt-get", "install", "-y", "libxcb1-dev"],
            ],
        )

    def test_linux_elevation_uses_askpass_only_when_configured(self):
        with (
            mock.patch.object(run_packaging.os, "geteuid", return_value=1000),
            mock.patch.object(run_packaging, "require", return_value="/usr/bin/sudo"),
            mock.patch.dict(os.environ, {}, clear=True),
        ):
            self.assertEqual(run_packaging.linux_elevation(), ["/usr/bin/sudo"])
            with mock.patch.dict(os.environ, {"SUDO_ASKPASS": "/usr/bin/askpass"}):
                self.assertEqual(
                    run_packaging.linux_elevation(), ["/usr/bin/sudo", "-A"]
                )

    def test_rejects_an_unsupported_operating_system(self):
        with self.assertRaises(run_packaging.PackagingFailure):
            run_packaging.build_for_system("FreeBSD")

    def test_rejects_packages_not_available_on_the_current_system(self):
        with self.assertRaisesRegex(run_packaging.PackagingFailure, "unsupported package"):
            run_packaging.build_for_system("Linux", ("dmg",))

    def test_selects_only_the_native_windows_cpu_target(self):
        for machine, target in (
            ("AMD64", ("x64", "x86_64-pc-windows-msvc")),
            ("x86_64", ("x64", "x86_64-pc-windows-msvc")),
            ("ARM64", ("arm64", "aarch64-pc-windows-msvc")),
            ("aarch64", ("arm64", "aarch64-pc-windows-msvc")),
        ):
            with self.subTest(machine=machine):
                self.assertEqual(
                    run_packaging.windows_target_for_machine(machine), target
                )

    def test_rejects_an_unsupported_windows_cpu_architecture(self):
        with self.assertRaisesRegex(
            run_packaging.PackagingFailure, "unsupported Windows CPU architecture"
        ):
            run_packaging.windows_target_for_machine("x86")

    def test_windows_packaging_builds_only_the_detected_cpu_target(self):
        for machine, architecture, target in (
            ("AMD64", "x64", "x86_64-pc-windows-msvc"),
            ("ARM64", "arm64", "aarch64-pc-windows-msvc"),
        ):
            with self.subTest(machine=machine):
                with (
                    mock.patch.object(
                        run_packaging.platform, "machine", return_value=machine
                    ),
                    mock.patch.object(
                        run_packaging, "require", side_effect=lambda name: name
                    ),
                    mock.patch.object(
                        run_packaging, "workspace_version", return_value="0.14.0"
                    ),
                    mock.patch.object(
                        run_packaging, "inno_setup_compiler", return_value="ISCC.exe"
                    ),
                    mock.patch.object(run_packaging, "command") as command,
                ):
                    run_packaging.build_windows_installers()

                self.assertEqual(command.call_count, 4)
                self.assertEqual(command.call_args_list[1].args[0][3], target)
                self.assertIn(target, command.call_args_list[2].args[0])
                self.assertIn(
                    f"/DArch={architecture}", command.call_args_list[3].args[0]
                )


if __name__ == "__main__":
    unittest.main()
