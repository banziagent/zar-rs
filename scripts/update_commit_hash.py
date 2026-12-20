#!/usr/bin/env python3
"""Script to update commit hash to a specific tag or the latest in git in PKGBUILD and io.github.brmmm3.Zarg.yml files."""

import subprocess
import sys
from pathlib import Path


def get_commit_hash(reference: str = "HEAD") -> str:
    """Get commit hash from git reference (tag or HEAD)."""
    result = subprocess.run(
        ["git", "rev-parse", reference],
        capture_output=True,
        text=True,
        check=True,
        cwd=Path(__file__).parent.parent,
    )
    return result.stdout.strip()


def update_pkgbuild(commit_hash: str, pkgbuild_path: Path) -> None:
    """Update the _commit variable in PKGBUILD file."""
    content = pkgbuild_path.read_text(encoding="utf-8")

    # Replace the _commit value - Pattern: _commit=<hash> on its own line
    import re
    content = re.sub(
        r"^_commit=.*$",
        f"_commit={commit_hash}",
        content,
        flags=re.MULTILINE,
    )

    # Also update the source URL if it uses the commit
    # source=("$pkgname-$_commit.tar.gz::$url/archive/$_commit.tar.gz")
    # This already references $_commit so it will work automatically

    pkgbuild_path.write_text(content, encoding="utf-8")
    print(f"Updated PKGBUILD: _commit={commit_hash}")


def update_yml(commit_hash: str, yml_path: Path) -> None:
    """Update the commit hash in io.github.brmmm3.Zarg.yml file."""
    content = yml_path.read_text(encoding="utf-8")

    # Replace the commit line
    import re
    content = re.sub(
        r"^        commit: .*$",
        f"        commit: {commit_hash}",
        content,
        flags=re.MULTILINE,
    )

    yml_path.write_text(content, encoding="utf-8")
    print(f"Updated io.github.brmmm3.Zarg.yml: commit={commit_hash}")


def main() -> None:
    """Main function to update commit hashes."""
    # Parse optional tag argument
    args = sys.argv[1:]
    tag = None
    if args and args[0].startswith("--tag="):
        tag = args[0][len("--tag="):]
    elif args:
        # First arg could be a tag name
        tag = args[0]

    # Get commit hash from specified tag or fallback to HEAD
    if tag:
        commit_hash = get_commit_hash(tag)
        print(f"Using commit hash from tag '{tag}': {commit_hash}")
    else:
        commit_hash = get_commit_hash("HEAD")
        print(f"Using latest commit hash (HEAD): {commit_hash}")

    # Define file paths (relative to workspace root)
    workspace_root = Path(__file__).parent.parent
    pkgbuild_path = workspace_root / "packaging" / "linux" / "arch" / "PKGBUILD"
    yml_path = workspace_root / "io.github.brmmm3.Zarg.yml"

    # Update PKGBUILD if it exists
    if pkgbuild_path.exists():
        update_pkgbuild(commit_hash, pkgbuild_path)
    else:
        print(f"Warning: PKGBUILD not found at {pkgbuild_path}")

    # Update io.github.brmmm3.Zarg.yml if it exists
    if yml_path.exists():
        update_yml(commit_hash, yml_path)
    else:
        print(f"Warning: io.github.brmmm3.Zarg.yml not found at {yml_path}")

    print("Commit hash update complete!")


if __name__ == "__main__":
    main()