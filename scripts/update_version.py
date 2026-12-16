#!/usr/bin/env python3
"""Update current project package versions without changing release history or hashes."""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VERSION_PATTERN = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
PACKAGE_NAMES = ("zar-rs",)
WINGET_PACKAGE = Path("packaging/windows/winget/Brmmm3.ZarRs")
WINGET_FILES = (
    "Brmmm3.ZarRs.yaml",
    "Brmmm3.ZarRs.installer.yaml",
    "Brmmm3.ZarRs.locale.en-US.yaml",
)
FIXED_FILES = (
    "Cargo.toml",
    "Cargo.lock",
    "bindings/pyzarlib/pyproject.toml",
    "bindings/jzarlib-ffm/pom.xml",
    "bindings/jzarlib-jni/pom.xml",
    "bindings/csharpzarlib/ZarLib/ZarLib.csproj",
    "bindings/wasizarlib/nodejs/package.json",
    "bindings/wasizarlib/nodejs/package-lock.json",
    "bindings/wasizarlib/README.md",
    "io.github.brmmm3.Zarg.yml",
    "packaging/linux/io.github.brmmm3.Zarg.yml",
    "packaging/linux/io.github.brmmm3.Zarg.metainfo.xml",
    "snapcraft.yaml",
    "doc/installing.md",
    "packaging/windows/zar-rs.iss",
    "README.md",
    "packaging/README.md",
    "packaging/windows/deploy-nuget.sh",
    "packaging/linux/arch/PKGBUILD",
    *(f"packaging/windows/scoop/{name}.json" for name in PACKAGE_NAMES),
    *(
        f"packaging/windows/chocolatey/zar-rs/{file}"
        for file in ("zarg.nuspec", "tools/chocolateyInstall.ps1", "deploy-choco.ps1")
    ),
)


def manifest_paths(root: Path) -> list[Path]:
    workspace = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    members = workspace["workspace"]["members"]
    manifests = {
        directory / "Cargo.toml"
        for member in members
        for directory in root.glob(member)
        if directory.is_dir()
    }
    return sorted(
        {root / path for path in FIXED_FILES}
        | manifests
        | set(winget_manifest_paths(root))
    )


def winget_manifest_paths(root: Path) -> tuple[Path, ...]:
    package_directory = root / WINGET_PACKAGE
    version_directories = [
        path
        for path in package_directory.iterdir()
        if path.is_dir()
        and all((path / filename).is_file() for filename in WINGET_FILES)
    ]
    if len(version_directories) != 1:
        raise ValueError(
            "expected exactly one complete Brmmm3.ZarRs winget version directory"
        )
    version_directory = version_directories[0]
    if re.fullmatch(VERSION_PATTERN, version_directory.name) is None:
        raise ValueError(
            f"winget manifest directory is not a stable version: {version_directory.name}"
        )
    return tuple(version_directory / filename for filename in WINGET_FILES)


def replace_field(text: str, pattern: str, value: str, expected: int = 1) -> str:
    updated, count = re.subn(
        pattern, lambda match: match[1] + value + match[2], text, flags=re.MULTILINE
    )
    if count != expected:
        raise ValueError(
            f"expected {expected} version field(s), found {count}: {pattern}"
        )
    return updated


def toml_version(text: str, section: str, version: str) -> str:
    pattern = (
        rf"(?s)(^\[{re.escape(section)}\]\r?\n"
        rf"(?:(?!^\[).)*?^[ \t]*version[ \t]*=[ \t]*\")[^\"]+(\")"
    )
    return replace_field(text, pattern, version)


def release_urls(text: str, version: str) -> str:
    pattern = (
        r"((?:https://github\.com/brmmm3/zar-rs/(?:releases/(?:download|tag)|blob)"
        r"|https://raw\.githubusercontent\.com/brmmm3/zar-rs)/)"
        + VERSION_PATTERN
        + r'([/<"\s])'
    )
    count = len(re.findall(pattern, text))
    if not count:
        raise ValueError("no versioned ZAR release URLs found")
    return replace_field(text, pattern, version, expected=count)


def json_text(text: str, data: dict[str, object]) -> str:
    indent_match = re.search(r'\n([ \t]+)"', text)
    if indent_match is None:
        raise ValueError("cannot determine JSON indentation")
    newline = "\r\n" if "\r\n" in text else "\n"
    updated = json.dumps(data, indent=indent_match[1], ensure_ascii=False)
    if text.endswith("\n"):
        updated += "\n"
    return updated.replace("\n", newline)


def plan_updates(root: Path, version: str) -> dict[Path, str]:
    if re.fullmatch(VERSION_PATTERN, version) is None:
        raise ValueError(
            "version must be a stable MAJOR.MINOR.PATCH without leading zeros"
        )
    winget_paths = winget_manifest_paths(root)
    winget_directory = winget_paths[0].parent
    winget_target_directory = winget_directory.with_name(version)
    if winget_target_directory != winget_directory and winget_target_directory.exists():
        raise ValueError(
            f"winget target directory already exists: {winget_target_directory}"
        )
    original = {
        path: path.read_bytes().decode("utf-8") for path in manifest_paths(root)
    }
    updated = original.copy()
    workspace = tomllib.loads(original[root / "Cargo.toml"])
    old_version = workspace["workspace"]["package"]["version"]
    cargo_paths = [path for path in original if path.name == "Cargo.toml"]
    local_names: set[str] = set()
    local_directories = {path.parent.resolve() for path in cargo_paths}
    for path in cargo_paths:
        text = updated[path]
        data = tomllib.loads(text)
        if path == root / "Cargo.toml":
            text = toml_version(text, "workspace.package", version)
        if "package" in data:
            local_names.add(data["package"]["name"])
            if isinstance(data["package"].get("version"), str):
                text = toml_version(text, "package", version)

        def dependency(match: re.Match[str]) -> str:
            line = match[0]
            spec = next(iter(tomllib.loads(line.strip()).values()))
            if (
                "path" in spec
                and "version" in spec
                and (path.parent / spec["path"]).resolve() in local_directories
            ):
                return replace_field(line, r'(\bversion\s*=\s*")[^"]+(")', version)
            return line

        updated[path] = re.sub(
            r"^[ \t]*[\w-]+[ \t]*=[ \t]*\{[^{}\r\n]*\}",
            dependency,
            text,
            flags=re.MULTILINE,
        )

    lock_path = root / "Cargo.lock"
    lock_names: set[str] = set()

    def locked_package(match: re.Match[str]) -> str:
        block = match[0]
        package = tomllib.loads(block)["package"][0]
        if package["name"] in local_names and "source" not in package:
            lock_names.add(package["name"])
            return replace_field(block, r'(^version = ")[^"]+(")', version)
        return block

    updated[lock_path] = re.sub(
        r"^\[\[package\]\].*?(?=^\[\[package\]\]|\Z)",
        locked_package,
        original[lock_path],
        flags=re.MULTILINE | re.DOTALL,
    )
    if lock_names != local_names:
        raise ValueError("Cargo.lock does not contain every workspace package")
    for name in local_names:
        updated[lock_path] = updated[lock_path].replace(
            f'"{name} {old_version}"', f'"{name} {version}"'
        )

    path = root / "bindings/pyzarlib/pyproject.toml"
    updated[path] = toml_version(original[path], "project", version)
    for name in ("ffm", "jni"):
        path = root / f"bindings/jzarlib-{name}/pom.xml"
        updated[path] = replace_field(
            original[path],
            rf"(<artifactId>jzarlib-{name}</artifactId>\s*<version>)[^<]+(</version>)",
            version,
        )
    path = root / "bindings/csharpzarlib/ZarLib/ZarLib.csproj"
    updated[path] = replace_field(
        original[path], r"(<Version>)[^<]+(</Version>)", version
    )
    for filename in ("package.json", "package-lock.json"):
        path = root / "bindings/wasizarlib/nodejs" / filename
        data = json.loads(original[path])
        data["version"] = version
        if filename == "package-lock.json":
            data["packages"][""]["version"] = version
        updated[path] = json_text(original[path], data)

    path = root / "bindings/wasizarlib/README.md"
    updated[path] = replace_field(
        original[path],
        rf"(npm install \./zar-rs-wasizarlib-node-){VERSION_PATTERN}(\.tgz)",
        version,
    )

    for name, nuspec in (("zar-rs", "zarg.nuspec"),):
        path = root / f"packaging/windows/scoop/{name}.json"
        data = json.loads(original[path])
        data["version"] = version
        for architecture in data["architecture"].values():
            architecture["url"] = release_urls(architecture["url"], version)
        updated[path] = json_text(original[path], data)
        package = root / "packaging/windows/chocolatey" / name
        path = package / nuspec
        updated[path] = release_urls(
            replace_field(original[path], r"(<version>)[^<]+(</version>)", version),
            version,
        )
        updated[path] = replace_field(
            updated[path],
            rf"(<iconUrl>https://cdn\.jsdelivr\.net/gh/brmmm3/zar-rs@){VERSION_PATTERN}(/zarlib-gui/assets/)",
            version,
        )
        path = package / "tools/chocolateyInstall.ps1"
        updated[path] = release_urls(original[path], version)
        path = package / "deploy-choco.ps1"
        updated[path] = replace_field(
            original[path],
            rf"(^choco push {re.escape(name)}\.){VERSION_PATTERN}(\.nupkg\b)",
            version,
        )

    for path in winget_paths:
        text = replace_field(
            original[path], rf"(^PackageVersion: ){VERSION_PATTERN}(\r?$)", version
        )
        if path.name != "Brmmm3.ZarRs.yaml":
            text = release_urls(text, version)
        updated[path] = text

    path = root / "packaging/windows/zar-rs.iss"
    updated[path] = replace_field(
        original[path], r'(#define AppVersion ")[^"]+(")', version
    )
    updated[path] = replace_field(
        updated[path], rf"(/DAppVersion=){VERSION_PATTERN}( )", version
    )
    for relative_path in (
        "io.github.brmmm3.Zarg.yml",
        "packaging/linux/io.github.brmmm3.Zarg.yml",
    ):
        path = root / relative_path
        updated[path] = replace_field(
            original[path],
            rf"(^[ \t]*tag: ){VERSION_PATTERN}([ \t\r\n])",
            version,
        )
    path = root / "snapcraft.yaml"
    updated[path] = replace_field(
        original[path], rf'(^version: "){VERSION_PATTERN}(")', version
    )
    path = root / "doc/installing.md"
    updated[path] = replace_field(
        original[path], rf"(/DAppVersion=){VERSION_PATTERN}([ \t])", version
    )
    path = root / "packaging/linux/io.github.brmmm3.Zarg.metainfo.xml"
    updated[path] = replace_field(
        original[path],
        rf'(<release version="){VERSION_PATTERN}(" date="[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}"[ \t]*/>)',
        version,
    )
    path = root / "README.md"
    updated[path] = replace_field(
        original[path], rf"(ci\.yml/badge\.svg\?branch=){VERSION_PATTERN}(\))", version
    )
    path = root / "packaging/README.md"
    updated[path] = replace_field(
        original[path],
        rf"(choco install zar-rs --version ){VERSION_PATTERN}( )",
        version,
    )
    updated[path] = replace_field(
        updated[path], rf"(/DAppVersion=){VERSION_PATTERN}([ \t])", version
    )
    updated[path] = replace_field(
        updated[path],
        rf"(scripts/(?:update_version|update_checksums)\.py ){VERSION_PATTERN}([ \t\r\n])",
        version,
        expected=4,
    )
    updated[path] = replace_field(
        updated[path],
        rf"(winget\\Brmmm3\.ZarRs\\){VERSION_PATTERN}(\r?$)",
        version,
    )
    path = root / "packaging/linux/arch/PKGBUILD"
    updated[path] = replace_field(
        original[path], rf"(^pkgver=){VERSION_PATTERN}([ \t\r]?$)", version
    )
    for path, text in updated.items():
        if path.suffix == ".toml" or path.name == "Cargo.lock":
            tomllib.loads(text)
        elif path.suffix in (".xml", ".csproj", ".nuspec"):
            ET.fromstring(text)
    return {path: text for path, text in updated.items() if text != original[path]}


def main(argv: list[str] | None = None, *, root: Path = ROOT) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="stable release version, for example 0.15.0")
    parser.add_argument(
        "--dry-run", action="store_true", help="preview without writing files"
    )
    args = parser.parse_args(argv)
    try:
        winget_directory = winget_manifest_paths(root)[0].parent
        winget_target_directory = winget_directory.with_name(args.version)
        updates = plan_updates(root, args.version)
        for path, text in updates.items():
            if not args.dry_run:
                path.write_bytes(text.encode("utf-8"))
            print(
                f"{'Would update' if args.dry_run else 'Updated'} {path.relative_to(root)}"
            )
        if winget_target_directory != winget_directory:
            if not args.dry_run:
                winget_directory.rename(winget_target_directory)
            print(
                f"{'Would rename' if args.dry_run else 'Renamed'} "
                f"{winget_directory.relative_to(root)} to "
                f"{winget_target_directory.relative_to(root)}"
            )
        if not updates and winget_target_directory == winget_directory:
            print(f"All package versions already match {args.version}.")
        print(
            "Warning: download checksums are unchanged. Replace Scoop, Chocolatey and winget "
            "checksums with hashes of the new release artifacts before publishing. "
            "Run scripts/update_checksums.py to refresh those checksums and the tagged "
            "Arch source revision before publishing or building.",
            file=sys.stderr,
        )
    except (OSError, ValueError, KeyError, ET.ParseError) as error:
        print(f"version update failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
