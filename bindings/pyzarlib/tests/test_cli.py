import argparse
import json
from pathlib import Path

import pyzarlib.cli as pyzarlib_cli
from pyzarlib.cli import main

import pyzarlib
import pytest


def test_timestamp_options_and_aliases() -> None:
    parser = pyzarlib_cli._parser()
    for command in ("create", "add"):
        for modification, creation, access in (
            ("--modification-time", "--creation-time", "--access-time"),
            ("--mt", "--ct", "--at"),
        ):
            args = parser.parse_args([command, modification, creation, access, "a.zar", "file"])
            assert args.modification_time
            assert args.creation_time
            assert args.access_time
        with pytest.raises(SystemExit):
            parser.parse_args([command, "--dates", "a.zar", "file"])


def test_python_zarc_cli_aliases_cover_archive_commands(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    monkeypatch.chdir(tmp_path)
    Path("input.txt").write_text("initial", encoding="utf-8")
    archive = "example.zar"

    assert main(["c", archive, "input.txt"]) == 0
    assert "Archive size:" in capsys.readouterr().out
    assert main(["i", "--json", archive]) == 0
    info_json = capsys.readouterr().out
    assert json.loads(info_json.splitlines()[0])["commit_count"] == 1

    Path("added.txt").write_text("added", encoding="utf-8")
    assert main(["a", archive, "added.txt"]) == 0
    capsys.readouterr()
    assert main(["k", archive]) == 0
    assert "2 commit(s)" in capsys.readouterr().out
    commit_ids = [commit["id"] for commit in pyzarlib.info_archive(archive)]
    assert main(["list", archive, "--to", commit_ids[0]]) == 0
    assert "added.txt" not in capsys.readouterr().out
    assert main(
        ["j", archive, "--from", commit_ids[0], "--to", commit_ids[1]]
    ) == 0
    capsys.readouterr()

    assert main(["l", archive]) == 0
    listing = capsys.readouterr().out
    assert "input.txt" in listing
    assert "added.txt" in listing

    assert main(["e", archive, "--output", "restore", "--dry-run"]) == 0
    dry_run = capsys.readouterr().out
    assert "write restore/input.txt" in dry_run
    assert "write restore/added.txt" in dry_run

    assert main(["r", archive, "added.txt"]) == 0
    capsys.readouterr()
    assert main(["list", archive]) == 0
    assert "added.txt" not in capsys.readouterr().out
    assert main(["u", archive, "1"]) == 0
    assert "Removed 1 trailing commit" in capsys.readouterr().out
    assert main(["list", archive]) == 0
    assert "added.txt" in capsys.readouterr().out


def test_python_zarc_cli_filelist_filters_inputs(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    monkeypatch.chdir(tmp_path)
    Path("keep.txt").write_text("keep", encoding="utf-8")
    Path("drop.txt").write_text("drop", encoding="utf-8")
    Path("drop.bin").write_bytes(b"drop")
    Path("filters.txt").write_text("*.txt\n-drop.txt\n", encoding="utf-8")

    assert main(
        [
            "create",
            "--filelist",
            "filters.txt",
            "filtered.zar",
            "keep.txt",
            "drop.bin",
        ]
    ) == 0
    capsys.readouterr()
    assert [entry["path"] for entry in pyzarlib.list_archive("filtered.zar")] == [
        "keep.txt"
    ]


def test_python_zarc_cli_creates_and_extracts_chacha_encrypted_archive(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    monkeypatch.chdir(tmp_path)
    Path("secret.txt").write_text("private", encoding="utf-8")
    Path("second.txt").write_text("another secret", encoding="utf-8")
    prompted_passwords = iter(
        [
            "first-password",
            "second-password",
            "first-password",
            "first-password",
            "second-password",
            "first-password",
            "second-password",
        ]
    )
    monkeypatch.setattr(
        pyzarlib_cli.getpass, "getpass", lambda _prompt: next(prompted_passwords)
    )

    assert main(
        [
            "create",
            "--password",
            "--aead",
            "chacha20-poly1305",
            "--encryption-scope",
            "data",
            "encrypted.zar",
            "secret.txt",
        ]
    ) == 0
    capsys.readouterr()

    assert main(
        [
            "add",
            "--password",
            "--password-for",
            "00000001",
            "encrypted.zar",
            "second.txt",
        ]
    ) == 0
    capsys.readouterr()

    password_options = [
        "--password-for",
        "00000001",
        "--password-for",
        "00000002",
    ]
    assert main(["check", *password_options, "encrypted.zar"]) == 0
    assert "2 commit(s)" in capsys.readouterr().out
    assert main(
        ["extract", *password_options, "--output", "restored", "encrypted.zar"]
    ) == 0
    capsys.readouterr()
    assert Path("restored/secret.txt").read_text(encoding="utf-8") == "private"
    assert Path("restored/second.txt").read_text(encoding="utf-8") == "another secret"


def test_cli_helpers_validate_filters_encoding_passwords_and_sizes(
    tmp_path: Path, monkeypatch
) -> None:
    filelist = tmp_path / "filters.txt"
    filelist.write_text("\n*.txt\n-drop.tmp\n", encoding="utf-8")
    args = argparse.Namespace(
        include_files=["*.md"],
        exclude_files=[],
        include_folders=[],
        exclude_folders=[],
        filelist=[filelist],
    )
    assert pyzarlib_cli._filters(args) == {
        "include_files": ["*.md", "*.txt"],
        "exclude_files": ["drop.tmp"],
        "include_folders": ["*.txt"],
        "exclude_folders": ["drop.tmp"],
    }

    filelist.write_text("-", encoding="utf-8")
    with pytest.raises(ValueError, match="empty filter"):
        pyzarlib_cli._filters(args)
    args.filelist = [tmp_path / "missing.txt"]
    with pytest.raises(ValueError, match="cannot read filter list"):
        pyzarlib_cli._filters(args)

    assert pyzarlib_cli._encoding(argparse.Namespace()) == {
        "block_size": 8 * 1024 * 1024,
        "compression_level": 3,
    }
    assert pyzarlib_cli._encoding(
        argparse.Namespace(block_size="auto", compression_level=-7)
    ) == {"block_size": 0, "compression_level": -7}
    assert pyzarlib_cli._encoding(
        argparse.Namespace(block_size="4k", compression_level=22)
    ) == {"block_size": 4096, "compression_level": 22}
    with pytest.raises(ValueError, match="invalid block size"):
        pyzarlib_cli._encoding(argparse.Namespace(block_size="invalid"))

    monkeypatch.setattr(pyzarlib_cli.getpass, "getpass", lambda _prompt: "secret")
    assert pyzarlib_cli._password(False) is None
    assert pyzarlib_cli._password(True) == b"secret"
    assert pyzarlib_cli._passwords(False, ["one", "two"]) == (
        None,
        {"one": b"secret", "two": b"secret"},
    )
    with pytest.raises(ValueError, match="more than once"):
        pyzarlib_cli._passwords(False, ["one", "one"])
    monkeypatch.setattr(pyzarlib_cli.getpass, "getpass", lambda _prompt: "")
    with pytest.raises(ValueError, match="must not be empty"):
        pyzarlib_cli._password(True)

    assert pyzarlib_cli._display_size(None) == "unavailable"
    assert pyzarlib_cli._display_size(512) == "512 B"
    assert pyzarlib_cli._display_size(1024) == "1.00 KiB"
    assert pyzarlib_cli._display_size(1024**3) == "1.00 GiB"
    assert pyzarlib_cli._display_size(1024**6) == "1048576.00 TiB"


def test_cli_info_check_and_list_render_metadata_and_entry_types(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(
        pyzarlib_cli,
        "info_archive",
        lambda *_args, **_kwargs: [
            {
                "id": "00000001",
                "size": None,
                "header_size": 1024,
                "data_size": 1024**2,
                "uncompressed_size": None,
                "ratio_percent": None,
                "header_encrypted": True,
                "data_encrypted": True,
                "encryption_algorithm": None,
                "details": {
                    "groups": {
                        "regular": {
                            "files": 2,
                            "compressed_size": 1024,
                            "uncompressed_size": 1024**2,
                        }
                    },
                    "deduplicated_files": 1,
                    "deduplicated_uncompressed_size": 2048,
                    "symlinks": 1,
                    "named_pipes": 1,
                    "unix_sockets": 2,
                    "devices": 1,
                },
            }
        ],
    )
    assert pyzarlib_cli._run(pyzarlib_cli._parser().parse_args(["info", "archive.zar"])) == 0
    info = capsys.readouterr().out
    assert "ratio=n/a encryption=header-and-data algorithm=none" in info
    assert "regular: 2 file(s)" in info
    assert "deduplicated files: 1" in info
    assert "special entries: 1 symlinks, 1 pipes, 2 Unix sockets, 1 devices" in info

    monkeypatch.setattr(
        pyzarlib_cli,
        "check_archive",
        lambda *_args, **_kwargs: {
            "commits": 2,
            "checked_blocks": 3,
            "recoveries": 1,
            "encrypted_blocks": 4,
            "logical_state_readable": False,
            "recovery_messages": ["recovered framing gap"],
        },
    )
    assert pyzarlib_cli._run(
        pyzarlib_cli._parser().parse_args(["check", "archive.zar"])
    ) == 1
    check = capsys.readouterr()
    assert "content not checked: 4 encrypted block(s)" in check.out
    assert "logical TOC consistency not fully checked" in check.out
    assert "recovery scan found 1" in check.out
    assert "recovered framing gap" in check.err

    monkeypatch.setattr(
        pyzarlib_cli,
        "list_archive",
        lambda *_args, **_kwargs: [
            {"path": "folder", "type": "directory"},
            {"path": "file.txt", "type": "file", "size": 7},
            {"path": "link", "type": "symlink", "target": "file.txt"},
            {"path": "pipe", "type": "named_pipe"},
            {
                "path": "device",
                "type": "device",
                "device_kind": "character",
                "major": 1,
                "minor": 3,
            },
        ],
    )
    assert pyzarlib_cli._run(
        pyzarlib_cli._parser().parse_args(["list", "archive.zar"])
    ) == 0
    listing = capsys.readouterr().out
    assert "folder/" in listing
    assert "file.txt\t7 bytes" in listing
    assert "link -> file.txt" in listing
    assert "pipe [named pipe]" in listing
    assert "device [character device 1:3]" in listing


def test_cli_create_auto_size_and_extract_dry_run_special_entries(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(
        pyzarlib_cli,
        "create_archive",
        lambda archive, *_args, **_kwargs: (
            Path(archive).write_bytes(b"archive")
            and {"warnings": ["input skipped"], "block_size": 4096}
        ),
    )
    create_args = pyzarlib_cli._parser().parse_args(
        ["create", "--block-size", "auto", "archive.zar", "input.txt"]
    )
    assert pyzarlib_cli._run(create_args) == 1
    create_output = capsys.readouterr()
    assert "automatic block size: 4096 bytes" in create_output.err
    assert "input skipped" in create_output.err
    assert "Archive size: 7 B" in create_output.out

    destination = (tmp_path / "restore").resolve()
    monkeypatch.setattr(
        pyzarlib_cli,
        "extract_archive",
        lambda *_args, **_kwargs: {
            "directories": [str(destination / "folder")],
            "files": [
                {"path": str(destination / "file.txt"), "type": "file", "size": 7},
                {
                    "path": str(destination / "link"),
                    "type": "symlink",
                    "target": "file.txt",
                },
                {"path": str(destination / "device"), "type": "device"},
            ],
        },
    )
    extract_args = pyzarlib_cli._parser().parse_args(
        ["extract", "--dry-run", "--output", str(destination), "archive.zar"]
    )
    assert pyzarlib_cli._run(extract_args) == 0
    output = capsys.readouterr().out
    assert f"create directory {destination / 'folder'}" in output
    assert f"write {destination / 'file.txt'} (7 bytes)" in output
    assert f"create symlink {destination / 'link'} -> file.txt" in output
    assert f"create device {destination / 'device'}" in output


@pytest.mark.parametrize(
    ("error", "exit_code"),
    [(OSError("disk"), 3), (ValueError("input"), 2), (RuntimeError("archive"), 4)],
)
def test_cli_main_reports_expected_error_codes(
    monkeypatch, capsys, error: Exception, exit_code: int
) -> None:
    def fail(_args):
        raise error

    monkeypatch.setattr(pyzarlib_cli, "_run", fail)
    assert main(["list", "archive.zar"]) == exit_code
    assert str(error) in capsys.readouterr().err
