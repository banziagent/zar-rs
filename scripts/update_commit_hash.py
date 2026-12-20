#!/usr/bin/env python3
"""Script to update commit hash to the latest in git in PKGBUILD and io.github.brmmm3.Zarg.yml files."""

import subprocess
import sys
from pathlib import Path


def get_latest_commit_hash() -> str:
    """Get the latest commit hash from git."""
    result = subprocess.run(
        ["git", "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
        cwd=Path(__file__).parent.parent,
    )
    return result.stdout.strip()


def update_pkgbuild(commit_hash: str, pkgbuild_path: Path) -> None:
    """Update the _commit variable in PKGBUILD file."""
    content = pkgbuild_path.read_text(encoding="utf-8")
    
    # Replace the _commit value - it's on line 20 and used in source
    # Pattern: _commit=<hash> on its own line
    import re
    content = re.sub(
        r"^_commit=.*$",
        f"_commit={commit_hash}",
        content,
        flags=re.MULTILINE,
    )
    
    # Also update the source URL if it uses the commit
    # source=("$pkgname-$_commit.tar.gz::$url/archive/$_commit.tar.gz")
    # This should already work since it references $_commit
    
    pkgbuild_path.write_text(content, encoding="utf-8")
    print(f"Updated PKGBUILD: _commit={commit_hash}")


def update_yml(commit_hash: str, yml_path: Path) -> None:
    """Update the commit hash in io.github.brmmm3.Zarg.yml file."""
    content = yml_path.read_text(encoding="utf-8")
    
    # Replace the commit line
    # commit: b72eec016573f49f3c37d59f2f0906d20801c4c8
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
    # Get the latest commit hash from git
    commit_hash = get_latest_commit_hash()
    print(f"Latest git commit hash: {commit_hash}")
    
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