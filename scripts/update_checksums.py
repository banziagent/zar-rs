"""Update package checksums and the pinned Arch source from a GitHub release."""

from __future__ import annotations

import argparse
import hashlib
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
from urllib.request import Request, urlopen

from update_version import (
    ROOT,
    VERSION_PATTERN,
    json_text,
    replace_field,
    winget_manifest_paths,
)

ASSETS = {
    "x86_64": "zar-rs-windows-x86_64.zip",
    "aarch64": "zar-rs-windows-aarch64.zip",
}
RELEASE = "https://github.com/brmmm3/zar-rs/releases"
REPOSITORY = "https://github.com/brmmm3/zar-rs"
COMMIT_PATTERN = r"[0-9a-f]{40}"


class ReleaseAssets(HTMLParser):
    def __init__(self, version: str) -> None:
        super().__init__()
        self.version = version
        self.links: set[str] = set()
        self.digests: dict[str, str] = {}

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        attributes = dict(attrs)
        if tag == "a":
            self.links.add(attributes.get("href") or "")
        elif tag == "clipboard-copy":
            label = attributes.get("aria-label") or ""
            prefix = "Copy to clipboard digest for "
            if label.startswith(prefix):
                name = label.removeprefix(prefix)
                value = attributes.get("value") or ""
                if name in ASSETS.values():
                    if (
                        name in self.digests
                        or re.fullmatch(r"sha256:[0-9a-fA-F]{64}", value) is None
                    ):
                        raise ValueError(
                            f"invalid or duplicate SHA-256 digest for {name}"
                        )
                    self.digests[name] = value[7:].lower()

    def checksums(self) -> dict[str, str]:
        for name in ASSETS.values():
            link = f"/brmmm3/zar-rs/releases/download/{self.version}/{name}"
            if link not in self.links or name not in self.digests:
                raise ValueError(
                    f"release {self.version} is missing the asset or SHA-256 digest for {name}"
                )
        return {
            architecture: self.digests[name] for architecture, name in ASSETS.items()
        }


def release_api_checksums(payload: object) -> dict[str, str]:
    if not isinstance(payload, dict) or not isinstance(payload.get("assets"), list):
        raise ValueError("GitHub release response does not contain an asset list")

    assets_by_name = {name: architecture for architecture, name in ASSETS.items()}
    digests: dict[str, str] = {}
    for asset in payload["assets"]:
        if not isinstance(asset, dict):
            continue
        name = asset.get("name")
        if not isinstance(name, str) or name not in assets_by_name:
            continue
        digest = asset.get("digest")
        if (
            name in digests
            or not isinstance(digest, str)
            or re.fullmatch(r"sha256:[0-9a-fA-F]{64}", digest) is None
        ):
            raise ValueError(f"invalid or duplicate SHA-256 digest for {name}")
        digests[name] = digest[7:].lower()

    for name in assets_by_name:
        if name not in digests:
            raise ValueError(
                f"GitHub release is missing the asset or SHA-256 digest for {name}"
            )
    return {architecture: digests[name] for architecture, name in ASSETS.items()}


def fetch_checksums_from_gh(version: str) -> dict[str, str]:
    gh = shutil.which("gh")
    if gh is None:
        raise FileNotFoundError("GitHub CLI 'gh' is not installed")
    result = subprocess.run(
        [
            gh,
            "release",
            "view",
            version,
            "--repo",
            "brmmm3/zar-rs",
            "--json",
            "assets",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    return release_api_checksums(json.loads(result.stdout))


def fetch_public_checksums(version: str) -> dict[str, str]:
    request = Request(
        f"{RELEASE}/expanded_assets/{version}",
        headers={"User-Agent": "zar-rs-checksum-updater"},
    )
    with urlopen(request, timeout=30) as response:
        page = response.read().decode("utf-8")
    assets = ReleaseAssets(version)
    assets.feed(page)
    return assets.checksums()


def fetch_checksums(version: str) -> dict[str, str]:
    try:
        return fetch_checksums_from_gh(version)
    except (OSError, subprocess.CalledProcessError, ValueError) as gh_error:
        try:
            return fetch_public_checksums(version)
        except (OSError, ValueError) as page_error:
            raise ValueError(
                "could not read release digests from GitHub CLI "
                f"({gh_error}) or the public release page ({page_error}); "
                "authenticate with `gh auth login` to read draft releases"
            ) from page_error


def fetch_tag_commit(version: str) -> str:
    request = Request(
        f"https://api.github.com/repos/brmmm3/zar-rs/commits/{version}",
        headers={
            "Accept": "application/vnd.github+json",
            "User-Agent": "zar-rs-checksum-updater",
        },
    )
    with urlopen(request, timeout=30) as response:
        payload = json.loads(response.read().decode("utf-8"))
    commit = payload.get("sha") if isinstance(payload, dict) else None
    if not isinstance(commit, str) or re.fullmatch(COMMIT_PATTERN, commit) is None:
        raise ValueError(f"release tag {version} did not resolve to a commit hash")
    return commit


def fetch_pkgbuild_checksum(commit: str) -> str:
    if re.fullmatch(COMMIT_PATTERN, commit) is None:
        raise ValueError("expected a 40-character lowercase commit hash")
    request = Request(
        f"{REPOSITORY}/archive/{commit}.tar.gz",
        headers={"User-Agent": "zar-rs-checksum-updater"},
    )
    digest = hashlib.sha256()
    with urlopen(request, timeout=60) as response:
        while chunk := response.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def plan_updates(
    root: Path,
    version: str,
    checksums: dict[str, str],
    commit: str,
    pkgbuild_checksum: str,
) -> dict[Path, str]:
    if re.fullmatch(VERSION_PATTERN, version) is None:
        raise ValueError(
            "version must be a stable MAJOR.MINOR.PATCH without leading zeros"
        )
    if set(checksums) != set(ASSETS) or any(
        re.fullmatch(r"[0-9a-f]{64}", digest) is None for digest in checksums.values()
    ):
        raise ValueError("expected a SHA-256 digest for each Windows release asset")
    if re.fullmatch(COMMIT_PATTERN, commit) is None:
        raise ValueError("expected a 40-character lowercase commit hash")
    if re.fullmatch(r"[0-9a-f]{64}", pkgbuild_checksum) is None:
        raise ValueError("expected a SHA-256 digest for the Arch source archive")

    updated: dict[Path, str] = {}
    for package, architectures in (
        ("zar-rs", {"64bit": "x86_64", "arm64": "aarch64"}),
    ):
        scoop = root / f"packaging/windows/scoop/{package}.json"
        original = scoop.read_bytes().decode("utf-8")
        data = json.loads(original)
        if data["version"] != version or set(data["architecture"]) != set(
            architectures
        ):
            raise ValueError(
                f"{scoop}: version or architectures do not match {version}"
            )
        for architecture, asset in architectures.items():
            entry = data["architecture"][architecture]
            if entry["url"] != f"{RELEASE}/download/{version}/{ASSETS[asset]}":
                raise ValueError(f"{scoop}: unexpected release URL for {architecture}")
            entry["hash"] = checksums[asset]
        updated[scoop] = json_text(original, data)

        installer = (
            root / f"packaging/windows/chocolatey/{package}/tools/chocolateyInstall.ps1"
        )
        original = installer.read_bytes().decode("utf-8")
        if f"{RELEASE}/download/{version}/zar-rs-windows-$arch.zip" not in original:
            raise ValueError(f"{installer}: unexpected release URL")
        text = original
        for architecture, asset in architectures.items():
            name = "AMD64" if architecture == "64bit" else "ARM64"
            arch = "x86_64" if architecture == "64bit" else "aarch64"
            pattern = (
                rf"('{name}'\s*\{{\s*\$arch\s*=\s*'{arch}'\s*\$checksum\s*=\s*')"
                r"[0-9a-fA-F]{64}(')"
            )
            text, count = re.subn(
                pattern, lambda match: match[1] + checksums[asset] + match[2], text
            )
            if count != 1:
                raise ValueError(
                    f"{installer}: expected one checksum for {name}, found {count}"
                )
        updated[installer] = text

    winget_paths = winget_manifest_paths(root)
    if winget_paths[0].parent.name != version:
        raise ValueError(
            f"{winget_paths[0].parent}: winget version does not match {version}"
        )
    installer = winget_paths[1]
    original = installer.read_bytes().decode("utf-8")
    if re.findall(r"^PackageVersion: (.+?)\r?$", original, re.MULTILINE) != [version]:
        raise ValueError(f"{installer}: package version does not match {version}")
    blocks = re.split(r"(?=^- Architecture: )", original, flags=re.MULTILINE)
    architectures = {"x64": "x86_64", "arm64": "aarch64"}
    seen: set[str] = set()
    for index in range(1, len(blocks)):
        block = blocks[index]
        match = re.match(r"- Architecture: ([^\r\n]+)\r?\n", block)
        if match is None or match[1] not in architectures or match[1] in seen:
            raise ValueError(
                f"{installer}: unexpected or duplicate winget architecture"
            )
        architecture = match[1]
        seen.add(architecture)
        asset = architectures[architecture]
        urls = re.findall(r"^  InstallerUrl: (.+?)\r?$", block, re.MULTILINE)
        if urls != [f"{RELEASE}/download/{version}/{ASSETS[asset]}"]:
            raise ValueError(f"{installer}: unexpected release URL for {architecture}")
        blocks[index] = replace_field(
            block,
            r"(^  InstallerSha256: )[0-9a-fA-F]{64}(\r?$)",
            checksums[asset],
        )
    if seen != set(architectures):
        raise ValueError(f"{installer}: missing winget architectures")
    updated[installer] = "".join(blocks)

    arch = root / "packaging/linux/arch/PKGBUILD"
    original = arch.read_bytes().decode("utf-8")
    pkgvers = re.findall(
        rf"^pkgver=({VERSION_PATTERN})\r?$", original, flags=re.MULTILINE
    )
    if pkgvers != [version]:
        raise ValueError(f"{arch}: pkgver does not match release {version}")
    text = replace_field(original, rf"(^_commit=){COMMIT_PATTERN}(\r?$)", commit)
    updated[arch] = replace_field(
        text,
        r"(^sha256sums=\(')[0-9a-f]{64}('\)\r?$)",
        pkgbuild_checksum,
    )

    return {
        path: text
        for path, text in updated.items()
        if text.encode("utf-8") != path.read_bytes()
    }


def main(argv: list[str] | None = None, *, root: Path = ROOT) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "version", nargs="?", help="release version (defaults to the Scoop version)"
    )
    parser.add_argument(
        "--dry-run", action="store_true", help="preview without writing files"
    )
    args = parser.parse_args(argv)
    try:
        version = (
            args.version
            or json.loads((root / "packaging/windows/scoop/zar-rs.json").read_bytes())[
                "version"
            ]
        )
        if re.fullmatch(VERSION_PATTERN, version) is None:
            raise ValueError(
                "version must be a stable MAJOR.MINOR.PATCH without leading zeros"
            )
        checksums = fetch_checksums(version)
        commit = fetch_tag_commit(version)
        pkgbuild_checksum = fetch_pkgbuild_checksum(commit)
        updates = plan_updates(root, version, checksums, commit, pkgbuild_checksum)
        for path, text in updates.items():
            if not args.dry_run:
                path.write_bytes(text.encode("utf-8"))
            print(
                f"{'Would update' if args.dry_run else 'Updated'} {path.relative_to(root)}"
            )
        if not updates:
            print(f"All packaging checksums already match release {version}.")
    except (OSError, ValueError, KeyError) as error:
        print(f"checksum update failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
