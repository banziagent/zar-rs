"""Clean Cargo artifacts and generated files from the repository."""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parent.parent


def clear_repository(root: Path, *, dry_run: bool = False) -> None:
    if dry_run:
        print("Would run: cargo clean")
    else:
        subprocess.run(["cargo", "clean"], cwd=root, check=True)

    def raise_walk_error(error: OSError) -> None:
        raise error

    for current, dirs, _ in os.walk(root, topdown=True, onerror=raise_walk_error):
        parent = Path(current)
        for name in dirs[:]:
            path = parent / name
            if path.is_symlink():
                dirs.remove(name)
                continue
            relative = path.relative_to(root)
            parts = relative.parts
            remove = (
                name in {"__pycache__", ".pytest_cache"}
                or (
                    parts[0] == "bindings" and len(parts) > 1 and name in {"bin", "obj"}
                )
                or relative
                in {
                    Path("bindings/jzarlib-ffm/target"),
                    Path("bindings/jzarlib-jni/target"),
                    Path("bindings/wasizarlib/nodejs/dist"),
                    Path("bindings/wasizarlib/nodejs/node_modules"),
                    Path("testresults"),
                    Path("tmpdata"),
                    Path("userdata"),
                }
                or parent == root / "testdata"
            )
            if remove:
                print(
                    f"{'Would remove' if dry_run else 'Removing'}: {relative.as_posix()}"
                )
                if not dry_run:
                    shutil.rmtree(path)
                dirs.remove(name)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--dry-run", action="store_true", help="show what would be cleaned"
    )
    args = parser.parse_args(argv)
    clear_repository(ROOT, dry_run=args.dry_run)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
