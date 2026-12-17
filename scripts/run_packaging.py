"""Build packaging outputs for the current operating system and CPU architecture."""

from __future__ import annotations

import argparse
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import tomllib

ROOT = Path(__file__).resolve().parent.parent
LINUX_FORMATS = ("deb", "rpm", "appimage", "flatpak")
MACOS_FORMATS = ("dmg", "pkg")
WINDOWS_FORMATS = ("exe",)
WINDOWS_TARGETS = {
    "amd64": ("x64", "x86_64-pc-windows-msvc"),
    "x64": ("x64", "x86_64-pc-windows-msvc"),
    "x86_64": ("x64", "x86_64-pc-windows-msvc"),
    "arm64": ("arm64", "aarch64-pc-windows-msvc"),
    "aarch64": ("arm64", "aarch64-pc-windows-msvc"),
}
FLATPAK_RUNTIME = (
    "org.freedesktop.Platform//26.08",
    "org.freedesktop.Sdk//26.08",
    "org.freedesktop.Sdk.Extension.rust-stable//26.08",
)
APPIMAGETOOL_URL = (
    "https://github.com/AppImage/appimagetool/releases/download/continuous/"
    "appimagetool-x86_64.AppImage"
)


class PackagingFailure(Exception):
    """A required packaging tool or host capability is unavailable."""


def command(args: list[str], env: dict[str, str] | None = None) -> None:
    print("+", subprocess.list2cmdline(args), flush=True)
    subprocess.run(args, cwd=ROOT, env=env, check=True)


def packaging_environment(env: dict[str, str] | None = None) -> dict[str, str]:
    result = os.environ.copy() if env is None else env.copy()
    epoch = result.get("SOURCE_DATE_EPOCH", "").strip()
    if not epoch:
        epoch = subprocess.run(
            ["git", "-C", str(ROOT), "log", "-1", "--format=%ct", "HEAD"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()
    if re.fullmatch(r"[0-9]+", epoch) is None:
        raise PackagingFailure("SOURCE_DATE_EPOCH must be a non-negative integer")
    result["SOURCE_DATE_EPOCH"] = epoch
    return result


def require(name: str) -> str:
    path = shutil.which(name)
    if path is None:
        raise PackagingFailure(f"required tool not found: {name}")
    return path


def linux_elevation() -> list[str]:
    if hasattr(os, "geteuid") and os.geteuid() == 0:
        return []
    sudo = require("sudo")
    if os.environ.get("SUDO_ASKPASS"):
        return [sudo, "-A"]
    return [sudo]


def compiler_environment() -> dict[str, str]:
    env = os.environ.copy()
    machine = platform.machine().lower()
    if machine in ("x86_64", "amd64", "x64"):
        env["RUSTFLAGS"] = "-C target-cpu=x86-64"
        if platform.system() != "Windows":
            env["CFLAGS"] = "-march=x86-64"
            env["CXXFLAGS"] = "-march=x86-64"
    return env


def install_linux_tools(formats: tuple[str, ...] = LINUX_FORMATS) -> dict[str, str]:
    tools_env: dict[str, str] = {}
    apt_packages = []
    if any(fmt in formats for fmt in ("deb", "rpm", "appimage")):
        apt_packages.append("libxcb1-dev")
    if "rpm" in formats:
        apt_packages.append("rpm")
    if "appimage" in formats:
        apt_packages.append("curl")
    if "flatpak" in formats:
        apt_packages.extend(("flatpak", "flatpak-builder"))

    if apt_packages:
        apt_get = require("apt-get")
        elevate = linux_elevation()
        command([*elevate, apt_get, "update"])
        command([*elevate, apt_get, "install", "-y", *apt_packages])

    if "appimage" in formats:
        apt_get = require("apt-get")
        elevate = linux_elevation()
        try:
            command([*elevate, apt_get, "install", "-y", "libfuse2t64"])
        except subprocess.CalledProcessError:
            command([*elevate, apt_get, "install", "-y", "libfuse2"])

        appimagetool = Path(tempfile.gettempdir()) / "appimagetool"
        command([require("curl"), "-fsSL", "-o", str(appimagetool), APPIMAGETOOL_URL])
        appimagetool.chmod(0o755)
        tools_env["APPIMAGETOOL"] = str(appimagetool)
        tools_env["APPIMAGE_EXTRACT_AND_RUN"] = "1"

    if "flatpak" in formats:
        flatpak = require("flatpak")
        command(
            [
                flatpak,
                "remote-add",
                "--user",
                "--if-not-exists",
                "flathub",
                "https://flathub.org/repo/flathub.flatpakrepo",
            ]
        )
        command([flatpak, "install", "--user", "-y", "flathub", *FLATPAK_RUNTIME])

    return tools_env


def build_linux_packages(
    dist: Path | None = None,
    formats: tuple[str, ...] = LINUX_FORMATS,
) -> None:
    tools_env = install_linux_tools(formats)
    env = packaging_environment(compiler_environment())
    env.update(tools_env)
    if dist is not None:
        env["DIST_DIR"] = str(dist)
        env.pop("BIN_DIR", None)
        env.pop("SKIP_BUILD", None)
    script = ROOT / "packaging" / "linux" / "build-packages.sh"
    command(["bash", str(script), *formats], env)


def workspace_version() -> str:
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        return tomllib.load(manifest)["workspace"]["package"]["version"]


def windows_target_for_machine(machine: str) -> tuple[str, str]:
    target = WINDOWS_TARGETS.get(machine.lower())
    if target is None:
        raise PackagingFailure(f"unsupported Windows CPU architecture: {machine}")
    return target


def inno_setup_compiler() -> str:
    compiler = shutil.which("ISCC.exe") or shutil.which("ISCC")
    if compiler:
        return compiler
    candidates = (
        Path(os.environ.get("ProgramFiles(x86)", "")) / "Inno Setup 6" / "ISCC.exe",
        Path(os.environ.get("ProgramFiles", "")) / "Inno Setup 6" / "ISCC.exe",
    )
    for candidate in candidates:
        if candidate.is_file():
            return str(candidate)

    choco = shutil.which("choco")
    if choco is None:
        raise PackagingFailure(
            "Inno Setup 6 is required; install it or install Chocolatey to let this script install it"
        )
    command([choco, "install", "innosetup", "--no-progress", "-y"])
    for candidate in candidates:
        if candidate.is_file():
            return str(candidate)
    compiler = shutil.which("ISCC.exe") or shutil.which("ISCC")
    if compiler is None:
        raise PackagingFailure(
            "Inno Setup installation completed but ISCC.exe was not found"
        )
    return compiler


def build_windows_installers(dist: Path | None = None) -> None:
    rustup = require("rustup")
    cargo = require("cargo")
    command([rustup, "toolchain", "install", "stable", "--profile", "minimal"])
    iscc = inno_setup_compiler()
    version = workspace_version()
    installer = ROOT / "packaging" / "windows" / "zar-rs.iss"

    architecture, target = windows_target_for_machine(platform.machine())
    command([rustup, "target", "add", target, "--toolchain", "stable"])
    command(
        [
            cargo,
            "+stable",
            "build",
            "--release",
            "--bins",
            "--locked",
            "--target",
            target,
        ],
        env=packaging_environment(compiler_environment()),
    )
    binary_directory = ROOT / "target" / target / "release"
    args = [
        iscc,
        f"/DAppVersion={version}",
        f"/DArch={architecture}",
        f"/DSourceDir={binary_directory}",
    ]
    if dist is not None:
        args.append(f"/O{dist}")
    command([*args, str(installer)], env=packaging_environment())


def build_macos_packages(
    dist: Path | None = None,
    formats: tuple[str, ...] = MACOS_FORMATS,
) -> None:
    require("cargo")
    script = ROOT / "packaging" / "macos" / "build-packages.sh"
    env = packaging_environment(compiler_environment())
    if dist is not None:
        env["DIST_DIR"] = str(dist)
        env.pop("BIN_DIR", None)
        env.pop("SKIP_BUILD", None)
    command(["bash", str(script), *formats], env)


def build_for_system(system: str, packages: tuple[str, ...] | None = None) -> None:
    available = {
        "Linux": LINUX_FORMATS,
        "Windows": WINDOWS_FORMATS,
        "Darwin": MACOS_FORMATS,
    }.get(system)
    if available is None:
        raise PackagingFailure(f"packaging is not supported on {system}")
    selected = tuple(dict.fromkeys(packages or available))
    invalid = [package for package in selected if package not in available]
    if invalid:
        options = ", ".join(available)
        raise PackagingFailure(
            f"unsupported package for {system}: {', '.join(invalid)} (choose from {options})"
        )

    if system == "Linux":
        build_linux_packages(formats=selected)
    elif system == "Windows":
        build_windows_installers()
    elif system == "Darwin":
        build_macos_packages(formats=selected)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build packages for the current operating system."
    )
    parser.add_argument(
        "packages",
        nargs="*",
        metavar="PACKAGE",
        help=(
            "packages to build (Linux: deb, rpm, appimage, flatpak; "
            "macOS: dmg, pkg; Windows: exe). Defaults to all available packages."
        ),
    )
    args = parser.parse_args(argv)
    try:
        build_for_system(platform.system(), tuple(args.packages) or None)
    except (PackagingFailure, subprocess.CalledProcessError) as error:
        print(f"packaging failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
