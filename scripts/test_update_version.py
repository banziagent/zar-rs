import contextlib
import io
import json
from pathlib import Path
import re
import shutil
import tempfile
import tomllib
import unittest
import xml.etree.ElementTree as ET

import update_version


class VersionUpdateTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for source in update_version.manifest_paths(update_version.ROOT):
            target = self.root / source.relative_to(update_version.ROOT)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)

    def run_update(self, *args):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(
            io.StringIO()
        ) as stderr:
            result = update_version.main(list(args), root=self.root)
        return result, stderr.getvalue()

    def snapshot(self):
        return {
            path: path.read_bytes() for path in self.root.rglob("*") if path.is_file()
        }

    def test_updates_packages_without_changing_dependencies_or_hashes(self):
        before = self.snapshot()
        old_winget_directory = update_version.winget_manifest_paths(self.root)[0].parent
        self.assertEqual(self.run_update("3.2.1")[0], 0)
        manifests = update_version.manifest_paths(self.root)
        workspace = tomllib.loads((self.root / "Cargo.toml").read_text())
        self.assertEqual(workspace["workspace"]["package"]["version"], "3.2.1")
        local_names = set()
        for path in manifests:
            if path.name == "Cargo.toml" and path.parent != self.root:
                data = tomllib.loads(path.read_text())
                local_names.add(data["package"]["name"])
                self.assertEqual(data["package"]["version"], {"workspace": True})
                dependency = data.get("dependencies", {}).get("zarlib", {})
                if "version" in dependency:
                    self.assertEqual(dependency["version"], "3.2.1")
        lock_path = self.root / "Cargo.lock"
        old_lock = tomllib.loads(before[lock_path].decode())
        new_lock = tomllib.loads(lock_path.read_text())
        for old, new in zip(old_lock["package"], new_lock["package"], strict=True):
            if old["name"] in local_names and "source" not in old:
                self.assertEqual(new["version"], "3.2.1")
                self.assertEqual({**old, "version": "3.2.1"}, new)
            else:
                self.assertEqual(old, new)
        python = tomllib.loads(
            (self.root / "bindings/pyzarlib/pyproject.toml").read_text()
        )
        self.assertEqual(python["project"]["version"], "3.2.1")
        for flavor in ("ffm", "jni"):
            project = ET.parse(
                self.root / f"bindings/jzarlib-{flavor}/pom.xml"
            ).getroot()
            self.assertEqual(
                project.find("{http://maven.apache.org/POM/4.0.0}version").text, "3.2.1"
            )
        dotnet = ET.parse(self.root / "bindings/csharpzarlib/ZarLib/ZarLib.csproj")
        self.assertEqual(dotnet.find("./PropertyGroup/Version").text, "3.2.1")
        for filename in ("package.json", "package-lock.json"):
            path = self.root / "bindings/wasizarlib/nodejs" / filename
            old = json.loads(before[path])
            new = json.loads(path.read_bytes())
            self.assertEqual(new["version"], "3.2.1")
            old["version"] = "3.2.1"
            if filename == "package-lock.json":
                old["packages"][""]["version"] = "3.2.1"
            self.assertEqual(old, new)
        for relative_path in (
            "io.github.brmmm3.Zarg.yml",
            "packaging/linux/io.github.brmmm3.Zarg.yml",
        ):
            path = self.root / relative_path
            old_text = before[path].decode()
            updated_text = path.read_text(encoding="utf-8")
            self.assertIn("tag: 3.2.1", updated_text)
            self.assertIn(
                re.search(r"^[ \t]*commit: .+$", old_text, re.MULTILINE).group(),
                updated_text,
            )
        snapcraft = (self.root / "snapcraft.yaml").read_text(encoding="utf-8")
        self.assertIn('version: "3.2.1"', snapcraft)
        installing = (self.root / "doc/installing.md").read_text(encoding="utf-8")
        self.assertIn("/DAppVersion=3.2.1", installing)
        metainfo = (
            self.root / "packaging/linux/io.github.brmmm3.Zarg.metainfo.xml"
        ).read_text(encoding="utf-8")
        self.assertIn('<release version="3.2.1" date="2026-12-09" />', metainfo)
        for name, nuspec in (("zar-rs", "zarg.nuspec"),):
            path = self.root / f"packaging/windows/scoop/{name}.json"
            old = json.loads(before[path])
            new = json.loads(path.read_bytes())
            self.assertEqual(new["version"], "3.2.1")
            for architecture, values in new["architecture"].items():
                self.assertIn("/download/3.2.1/", values["url"])
                self.assertEqual(
                    values["hash"], old["architecture"][architecture]["hash"]
                )
            package = self.root / "packaging/windows/chocolatey" / name
            metadata = (
                ET.parse(package / nuspec)
                .getroot()
                .find(
                    "{http://schemas.microsoft.com/packaging/2015/06/nuspec.xsd}metadata"
                )
            )
            self.assertEqual(
                metadata.find(
                    "{http://schemas.microsoft.com/packaging/2015/06/nuspec.xsd}version"
                ).text,
                "3.2.1",
            )
            self.assertIn(
                "@3.2.1/zarlib-gui/assets/",
                metadata.find(
                    "{http://schemas.microsoft.com/packaging/2015/06/nuspec.xsd}iconUrl"
                ).text,
            )
            path = package / "tools/chocolateyInstall.ps1"
            self.assertEqual(
                path.read_bytes(),
                update_version.release_urls(before[path].decode(), "3.2.1").encode(),
            )
            deploy_script = (package / "deploy-choco.ps1").read_text(encoding="utf-8")
            self.assertIn(f"choco push {name}.3.2.1.nupkg", deploy_script)

        winget_directory = self.root / update_version.WINGET_PACKAGE / "3.2.1"
        self.assertFalse(old_winget_directory.exists())
        version_manifest = (winget_directory / "Brmmm3.ZarRs.yaml").read_text()
        installer_manifest = (
            winget_directory / "Brmmm3.ZarRs.installer.yaml"
        ).read_text()
        locale_manifest = (
            winget_directory / "Brmmm3.ZarRs.locale.en-US.yaml"
        ).read_text()
        for manifest in (version_manifest, installer_manifest, locale_manifest):
            self.assertIn("PackageVersion: 3.2.1", manifest)
        self.assertEqual(installer_manifest.count("/download/3.2.1/"), 2)
        old_installer = before[
            old_winget_directory / "Brmmm3.ZarRs.installer.yaml"
        ].decode()
        self.assertEqual(
            re.findall(r"InstallerSha256: (\w+)", installer_manifest),
            re.findall(r"InstallerSha256: (\w+)", old_installer),
        )
        self.assertIn("/releases/tag/3.2.1", locale_manifest)
        self.assertIn(
            "/blob/3.2.1/packaging/third-party-licenses/README.md", locale_manifest
        )
        self.assertEqual(update_version.plan_updates(self.root, "3.2.1"), {})

    def test_dry_run_and_invalid_versions_do_not_modify_files(self):
        before = self.snapshot()
        result, warning = self.run_update("3.2.1", "--dry-run")
        self.assertEqual(result, 0)
        self.assertIn("checksums are unchanged", warning)
        self.assertEqual(before, self.snapshot())
        for version in ("v1.2.3", "1.2", "01.2.3", "1.2.3-beta", "1.2.3\n"):
            with self.subTest(version=version):
                self.assertEqual(self.run_update(version)[0], 1)
                self.assertEqual(before, self.snapshot())

    def test_updates_release_examples_and_arch_version_without_touching_pin(self):
        arch = self.root / "packaging/linux/arch/PKGBUILD"
        packaging_readme = self.root / "packaging/README.md"
        original_arch = arch.read_text(encoding="utf-8")
        original_packaging = packaging_readme.read_text(encoding="utf-8")
        targets = {
            self.root / "README.md",
            self.root / "bindings/wasizarlib/README.md",
            packaging_readme,
            arch,
        }
        updates = update_version.plan_updates(self.root, "3.2.1")
        self.assertTrue(
            targets.issubset(updates)
        )
        self.assertNotIn(self.root / "packaging/windows/deploy-nuget.sh", updates)
        self.assertEqual(self.run_update("3.2.1")[0], 0)

        root_readme = (self.root / "README.md").read_text(encoding="utf-8")
        self.assertIn("ci.yml/badge.svg?branch=3.2.1", root_readme)
        wasi_readme = (self.root / "bindings/wasizarlib/README.md").read_text(
            encoding="utf-8"
        )
        self.assertIn("npm install ./zar-rs-wasizarlib-node-3.2.1.tgz", wasi_readme)

        updated_packaging = packaging_readme.read_text(encoding="utf-8")
        for script in ("update_version.py", "update_checksums.py"):
            self.assertIn(f"scripts/{script} 3.2.1 --dry-run", updated_packaging)
            self.assertIn(f"scripts/{script} 3.2.1\n", updated_packaging)
        self.assertIn("/DAppVersion=3.2.1", updated_packaging)
        self.assertIn("choco install zar-rs --version 3.2.1", updated_packaging)
        self.assertIn("winget\\Brmmm3.ZarRs\\3.2.1", updated_packaging)
        for line in original_packaging.splitlines():
            if "development commit." in line:
                self.assertIn(line, updated_packaging)

        self.assertIn(
            '-p:PackageVersion="$PACKAGE_VERSION"',
            (self.root / "packaging/windows/deploy-nuget.sh").read_text(),
        )
        updated_arch = arch.read_text(encoding="utf-8")
        self.assertIn("\npkgver=3.2.1\n", updated_arch)
        for line in original_arch.splitlines():
            if line.startswith(("_commit=", "sha256sums=")):
                self.assertIn(line, updated_arch)

    def test_missing_release_example_aborts_before_writing(self):
        path = update_version.winget_manifest_paths(self.root)[0]
        path.write_text(path.read_text().replace("PackageVersion:", "OtherVersion:"))
        before = self.snapshot()
        result, error = self.run_update("3.2.1")
        self.assertEqual(result, 1)
        self.assertIn("version update failed", error)
        self.assertEqual(before, self.snapshot())

    def test_malformed_manifest_aborts_before_writing_other_files(self):
        path = self.root / "bindings/wasizarlib/nodejs/package.json"
        path.write_text("{", encoding="utf-8")
        before = self.snapshot()
        result, error = self.run_update("3.2.1")
        self.assertEqual(result, 1)
        self.assertIn("version update failed", error)
        self.assertEqual(before, self.snapshot())

    def test_preserves_line_endings_and_historical_metadata(self):
        windows_files = [
            self.root / "Cargo.toml",
            self.root / "packaging/windows/scoop/zar-rs.json",
            self.root / "packaging/windows/chocolatey/zar-rs/zarg.nuspec",
            self.root / "packaging/windows/chocolatey/zar-rs/deploy-choco.ps1",
            self.root / "README.md",
            self.root / "bindings/wasizarlib/README.md",
            self.root / "packaging/README.md",
            self.root / "packaging/windows/deploy-nuget.sh",
            self.root / "packaging/linux/arch/PKGBUILD",
        ]
        for path in windows_files:
            path.write_bytes(
                path.read_bytes().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")
            )
        historical = self.root / "packaging/windows/winget/Example/0.1.0/Example.yaml"
        historical.parent.mkdir(parents=True)
        historical.write_text("PackageVersion: 0.1.0\n", encoding="utf-8")
        self.assertEqual(self.run_update("3.2.1")[0], 0)
        for path in windows_files:
            self.assertNotIn(b"\n", path.read_bytes().replace(b"\r\n", b""))
        self.assertEqual(historical.read_text(), "PackageVersion: 0.1.0\n")


if __name__ == "__main__":
    unittest.main()
