import io
import sys
import sysconfig
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pytest

import pyzarlib


def test_export_and_per_input_passwords(tmp_path: Path) -> None:
    source = tmp_path / "input.txt"
    archive = tmp_path / "source.zar"
    source.write_bytes(b"export and import parity")
    pyzarlib.create_archive(archive, [source])

    for suffix, password in (("zip", "zip-pass"), ("rar", "rar-pass")):
        exported = tmp_path / f"encrypted.{suffix}"
        imported = tmp_path / f"imported-{suffix}.zar"
        pyzarlib.export_archive(
            archive,
            exported,
            compression_method="rar" if suffix == "rar" else "deflate",
            output_password=password,
        )
        pyzarlib.create_archive(
            imported, [exported], input_passwords={str(exported): password.encode()}
        )
        assert pyzarlib.extract_archive_to_memory(imported) == {
            "input.txt": b"export and import parity"
        }
        with pytest.raises(RuntimeError, match="password"):
            pyzarlib.create_archive(tmp_path / f"wrong-{suffix}.zar", [exported])


def test_bounded_commit_rewrites(tmp_path: Path) -> None:
    first, second, archive = tmp_path / "first", tmp_path / "second", tmp_path / "archive.zar"
    third, overlay = tmp_path / "third", tmp_path / "overlay.zar"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    third.write_bytes(b"third")
    pyzarlib.create_archive(archive, [first])
    pyzarlib.add_archive(archive, [second])
    pyzarlib.create_archive(overlay, [third])
    original = archive.read_bytes()
    limits = {
        "max_archive_bytes": 1_000_000, "max_commits": 20,
        "max_total_header_size": 1_000_000, "max_frame_payload_size": 1_000_000,
        "max_uncompressed_block_size": 1_000_000, "max_blocks": 100,
        "max_logical_header_size": 1_000_000, "max_memory_kib": 0,
        "max_iterations": 0, "max_parallelism": 0, "max_total_kib_iterations": 0,
    }
    assert {item["path"] for item in pyzarlib.list_archive_bytes(original, limits=limits)} == {
        "first", "second"
    }
    assert [item["path"] for item in pyzarlib.list_archive_bytes(
        original, limits=limits, to="00000001"
    )] == ["first"]
    assert pyzarlib.read_custom_metadata_bytes(original, limits=limits) == {}
    source_stream = io.BytesIO(original)
    assert {item["path"] for item in pyzarlib.inspect_archive_stream(
        source_stream, "list", limits=limits
    )} == {"first", "second"}
    assert pyzarlib.inspect_archive_stream(source_stream, "metadata", limits=limits) == {}
    assert pyzarlib.list_commit_ids_bytes(original, limits=limits) == ["00000001", "00000002"]
    assert pyzarlib.inspect_archive_stream(source_stream, "commit_ids", limits=limits) == [
        "00000001", "00000002"
    ]
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.list_commit_ids_bytes(original, limits={**limits, "max_commits": 1})
    assert pyzarlib.inspect_archive_stream(
        source_stream, "extract", limits=limits, max_total_size=5, include_files=["first"]
    ) == {"first": b"first"}
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.inspect_archive_stream(source_stream, "extract", limits=limits, max_total_size=10)
    with pytest.raises(ValueError, match="max_total_size"):
        pyzarlib.inspect_archive_stream(source_stream, "extract", limits=limits)

    class BrokenSeek(io.BytesIO):
        def seek(self, offset, whence=0):
            raise OSError("seek deliberately failed")

    with pytest.raises(OSError, match="seek deliberately failed"):
        pyzarlib.inspect_archive_stream(BrokenSeek(original), "list", limits=limits)
    events = []
    assert pyzarlib.inspect_archive_stream(
        source_stream, "list", limits=limits,
        on_progress=lambda kind, message, value: events.append((kind, value))
    )
    assert sum(value for kind, value in events if kind == "advance") > 0
    with pytest.raises(RuntimeError, match="cancel"):
        pyzarlib.inspect_archive_stream(
            source_stream, "list", limits=limits, is_cancelled=lambda: True
        )
    events.clear()
    with pytest.raises(RuntimeError, match="cancel"):
        pyzarlib.inspect_archive_stream(
            source_stream, "list", limits=limits,
            on_progress=lambda kind, message, value: events.append((kind, value)),
            is_cancelled=lambda: any(kind == "advance" and value > 0 for kind, value in events),
        )
    assert any(kind == "advance" and value > 0 for kind, value in events)
    marker = ValueError("progress failed")
    def fail_progress(*args):
        raise marker
    with pytest.raises(ValueError) as failure:
        pyzarlib.inspect_archive_stream(
            source_stream, "list", limits=limits, on_progress=fail_progress
        )
    assert failure.value is marker
    appended = pyzarlib.append_archive_bytes(original, overlay.read_bytes(), limits=limits)
    assert {item["path"] for item in pyzarlib.list_archive_bytes(appended, limits=limits)} == {
        "first", "second", "third"
    }
    with pytest.raises(ValueError, match="new_password"):
        pyzarlib.append_archive_bytes(original, overlay.read_bytes(), limits=limits, password=b"old")
    removed = pyzarlib.remove_archive_bytes(original, ["first"], limits=limits)
    assert [item["path"] for item in pyzarlib.list_archive_bytes(removed, limits=limits)] == ["second"]
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.remove_archive_bytes(
            original, ["first"], limits={**limits, "max_archive_bytes": len(original)}
        )
    renamed_entries = pyzarlib.rename_archive_bytes(original, [("first", "moved")], limits=limits)
    assert {item["path"] for item in pyzarlib.list_archive_bytes(
        renamed_entries, limits=limits
    )} == {"moved", "second"}
    updated = pyzarlib.update_custom_metadata_bytes(
        original, limits=limits, set={"project": "test"}
    )
    assert pyzarlib.read_custom_metadata_bytes(updated, limits=limits) == {"project": "test"}
    trimmed = pyzarlib.remove_archive_commits_bytes(original, ["00000002"], limits=limits)
    assert [entry["path"] for entry in pyzarlib.list_archive_bytes(trimmed, limits=limits)] == ["first"]
    renamed = pyzarlib.update_commit_details_bytes(
        original, "00000002", limits=limits, name="release"
    )
    assert [entry["path"] for entry in pyzarlib.list_archive_bytes(
        renamed, limits=limits, commit_names=["release"]
    )] == ["second"]
    assert pyzarlib.resolve_commit_name_bytes(renamed, "release", limits=limits) == "00000002"
    assert pyzarlib.inspect_archive_stream(
        io.BytesIO(renamed), "resolve_name", name="release", limits=limits
    ) == "00000002"
    with pytest.raises(RuntimeError, match="not found"):
        pyzarlib.resolve_commit_name_bytes(renamed, "missing", limits=limits)
    duplicate = pyzarlib.update_commit_details_bytes(
        renamed, "00000001", limits=limits, name="release"
    )
    with pytest.raises(RuntimeError, match="ambiguous"):
        pyzarlib.resolve_commit_name_bytes(duplicate, "release", limits=limits)
    with pytest.raises(ValueError, match="name"):
        pyzarlib.inspect_archive_stream(io.BytesIO(renamed), "resolve_name", limits=limits)
    target = tmp_path / "target.zar"
    pyzarlib.create_archive(target, [first])
    target_bytes = target.read_bytes()
    options = dict(limits=limits, include_files=["first"])
    materialized = pyzarlib.apply_selected_view_bytes(updated, target_bytes, **options)
    assert pyzarlib.read_custom_metadata_bytes(materialized, limits=limits) == {"project": "test"}
    assert pyzarlib.extract_archive_bytes(materialized, limits=limits, max_total_size=5) == {
        "first": b"first"
    }
    byte_operations = [
        lambda **cb: pyzarlib.list_archive_bytes(original, limits=limits, **cb),
        lambda **cb: pyzarlib.read_custom_metadata_bytes(original, limits=limits, **cb),
        lambda **cb: pyzarlib.extract_archive_bytes(original, limits=limits, max_total_size=11, **cb),
        lambda **cb: pyzarlib.list_commit_ids_bytes(original, limits=limits, **cb),
        lambda **cb: pyzarlib.resolve_commit_name_bytes(renamed, "release", limits=limits, **cb),
        lambda **cb: pyzarlib.apply_selected_view_bytes(updated, target_bytes, **options, **cb),
        lambda **cb: pyzarlib.join_archive_bytes(original, "00000001", "00000002", limits=limits, **cb),
        lambda **cb: pyzarlib.remove_archive_bytes(original, ["first"], limits=limits, **cb),
        lambda **cb: pyzarlib.rename_archive_bytes(original, [("first", "moved")], limits=limits, **cb),
        lambda **cb: pyzarlib.update_custom_metadata_bytes(original, limits=limits, set={"project": "test"}, **cb),
        lambda **cb: pyzarlib.remove_archive_commits_bytes(original, ["00000002"], limits=limits, **cb),
        lambda **cb: pyzarlib.update_commit_details_bytes(original, "00000002", limits=limits, name="release", **cb),
        lambda **cb: pyzarlib.change_archive_encryption_bytes(original, "00000001", "00000002", "decrypt", limits=limits, **cb),
        lambda **cb: pyzarlib.append_archive_bytes(original, overlay.read_bytes(), limits=limits, **cb),
    ]
    for operation in byte_operations:
        advances = []
        operation(on_progress=lambda kind, _, value: advances.append(value) if kind == "advance" else None)
        assert sum(advances) > 0
        advances.clear()
        with pytest.raises(RuntimeError, match="cancel"):
            operation(
                on_progress=lambda kind, _, value: advances.append(value) if kind == "advance" else None,
                is_cancelled=lambda: bool(advances),
            )
        assert sum(advances) > 0
        failure = ValueError("byte callback failed")
        def fail_byte_progress(*args):
            raise failure
        with pytest.raises(ValueError) as raised:
            operation(on_progress=fail_byte_progress)
        assert raised.value is failure
    without_metadata = pyzarlib.inspect_archive_stream(
        io.BytesIO(updated), "materialize", target_bytes=target_bytes,
        include_metadata=False, **options
    )
    assert pyzarlib.read_custom_metadata_bytes(without_metadata, limits=limits) == {}
    with pytest.raises(RuntimeError, match="selected files"):
        pyzarlib.apply_selected_view_bytes(updated, target_bytes, limits=limits)
    with pytest.raises(RuntimeError, match="target archive size limit"):
        pyzarlib.apply_selected_view_bytes(
            updated, bytes(limits["max_archive_bytes"] + 1), **options
        )
    with pytest.raises(ValueError, match="target_bytes"):
        pyzarlib.inspect_archive_stream(io.BytesIO(updated), "materialize", limits=limits)
    with pytest.raises(ValueError, match="cannot set and remove"):
        pyzarlib.update_commit_details_bytes(
            original, "00000002", limits=limits, name="release", remove_name=True
        )
    with pytest.raises(ValueError, match="mode"):
        pyzarlib.change_archive_encryption_bytes(
            original, "00000001", "00000002", "invalid", limits=limits
        )
    with pytest.raises(ValueError, match="new_password"):
        pyzarlib.change_archive_encryption_bytes(
            original, "00000001", "00000002", "encrypt", limits=limits
        )
    assert archive.read_bytes() == original


@pytest.mark.skipif(sys.platform == "win32", reason="symlink creation may require privileges")
def test_bounded_materialization_preserves_selected_symlinks(tmp_path: Path) -> None:
    source, link = tmp_path / "file", tmp_path / "link"
    archive, target = tmp_path / "source.zar", tmp_path / "target.zar"
    source.write_bytes(b"content")
    link.symlink_to("file")
    pyzarlib.create_archive(archive, [source, link])
    pyzarlib.create_archive(target, [source])
    limits = {
        "max_archive_bytes": 1_000_000, "max_commits": 20,
        "max_total_header_size": 1_000_000, "max_frame_payload_size": 1_000_000,
        "max_uncompressed_block_size": 1_000_000, "max_blocks": 100,
        "max_logical_header_size": 1_000_000, "max_memory_kib": 0,
        "max_iterations": 0, "max_parallelism": 0, "max_total_kib_iterations": 0,
    }
    original, target_bytes = archive.read_bytes(), target.read_bytes()
    result = pyzarlib.apply_selected_view_bytes(original, target_bytes, limits=limits)
    entries = {entry["path"]: entry for entry in pyzarlib.list_archive_bytes(result, limits=limits)}
    assert entries["link"]["type"] == "symlink"
    assert entries["link"]["target"] == "file"
    result = pyzarlib.apply_selected_view_bytes(
        original, target_bytes, limits=limits, include_special_entries=False
    )
    assert [entry["path"] for entry in pyzarlib.list_archive_bytes(result, limits=limits)] == ["file"]


def test_bounded_encryption_roundtrip(tmp_path: Path) -> None:
    source, archive = tmp_path / "input", tmp_path / "archive.zar"
    source.write_bytes(b"content")
    pyzarlib.create_archive(archive, [source])
    original = archive.read_bytes()
    limits = {
        "max_archive_bytes": 1_000_000, "max_commits": 20,
        "max_total_header_size": 1_000_000, "max_frame_payload_size": 1_000_000,
        "max_uncompressed_block_size": 1_000_000, "max_blocks": 100,
        "max_logical_header_size": 1_000_000, "max_memory_kib": 1_000_000,
        "max_iterations": 20, "max_parallelism": 20, "max_total_kib_iterations": 10_000_000,
    }
    advances = []
    encrypted = pyzarlib.change_archive_encryption_bytes(
        original, "00000001", "00000001", "encrypt", limits=limits, new_password=b"secret",
        on_progress=lambda kind, _, value: advances.append(value) if kind == "advance" else None,
    )
    assert sum(advances) > 0
    assert pyzarlib.list_commit_ids_bytes(
        encrypted, limits={**limits, "max_memory_kib": 0}
    ) == ["00000001"]
    assert pyzarlib.inspect_archive_stream(
        io.BytesIO(encrypted), "commit_ids", limits={**limits, "max_memory_kib": 0}
    ) == ["00000001"]
    assert [entry["path"] for entry in pyzarlib.list_archive_bytes(
        encrypted, limits=limits, password=b"secret"
    )] == ["input"]
    assert pyzarlib.inspect_archive_stream(
        io.BytesIO(encrypted), "extract", limits=limits, password=b"secret", max_total_size=7
    ) == {"input": b"content"}
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.inspect_archive_stream(
            io.BytesIO(encrypted), "list",
            limits={**limits, "max_memory_kib": 0}, password=b"secret"
        )
    decrypted = pyzarlib.change_archive_encryption_bytes(
        encrypted, "00000001", "00000001", "decrypt", limits=limits, password=b"secret"
    )
    assert pyzarlib.extract_archive_bytes(decrypted, limits=limits, max_total_size=7) == {
        "input": b"content"
    }
    assert archive.read_bytes() == original


def test_join_archive_bytes_is_bounded_and_preserves_encryption(tmp_path: Path) -> None:
    first, second, archive = tmp_path / "first", tmp_path / "second", tmp_path / "archive.zar"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    pyzarlib.create_archive(archive, [first], password=b"old")
    pyzarlib.add_archive(archive, [second], password=b"old")
    original = archive.read_bytes()
    limits = {
        "max_archive_bytes": 10_000_000, "max_commits": 20,
        "max_total_header_size": 1_000_000, "max_frame_payload_size": 1_000_000,
        "max_uncompressed_block_size": 1_000_000, "max_blocks": 100,
        "max_logical_header_size": 1_000_000, "max_memory_kib": 1_000_000,
        "max_iterations": 20, "max_parallelism": 20, "max_total_kib_iterations": 10_000_000,
    }
    advances = []
    removed = pyzarlib.remove_archive_bytes(
        original, ["first"], limits=limits, password=b"old", new_password=b"new",
        on_progress=lambda kind, _, value: advances.append(value) if kind == "advance" else None,
    )
    assert sum(advances) > 0
    history = {"00000003": b"new"}
    assert [item["path"] for item in pyzarlib.list_archive_bytes(
        removed, limits=limits, password=b"old", passwords=history
    )] == ["second"]
    overlay_path = tmp_path / "overlay.zar"
    pyzarlib.create_archive(overlay_path, [first])
    advances.clear()
    appended = pyzarlib.append_archive_bytes(
        original, overlay_path.read_bytes(), limits=limits, password=b"old", new_password=b"new",
        on_progress=lambda kind, _, value: advances.append(value) if kind == "advance" else None,
    )
    assert sum(advances) > 0
    assert len(pyzarlib.list_commit_ids_bytes(appended, limits=limits)) == 3
    advances = []
    joined = pyzarlib.join_archive_bytes(
        original, "00000001", "00000002", limits=limits, password=b"old", new_password=b"new",
        on_progress=lambda kind, _, value: advances.append(value) if kind == "advance" else None,
    )
    assert sum(advances) > 0
    assert isinstance(joined, bytes)
    output = tmp_path / "joined.zar"
    output.write_bytes(joined)
    assert pyzarlib.extract_archive_to_memory(output, password=b"new") == {
        "first": b"first", "second": b"second"
    }
    assert pyzarlib.extract_archive_bytes(
        original, limits=limits, max_total_size=11, password=b"old"
    ) == {"first": b"first", "second": b"second"}
    assert pyzarlib.extract_archive_bytes(
        original, limits=limits, max_total_size=5, password=b"old", include_files=["first"]
    ) == {"first": b"first"}
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.extract_archive_bytes(
            original, limits=limits, max_total_size=10, password=b"old"
        )
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.extract_archive_bytes(
            original, limits={**limits, "max_memory_kib": 0}, max_total_size=11, password=b"old"
        )
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.join_archive_bytes(
            original, "00000001", "00000002", limits={**limits, "max_archive_bytes": 1}
        )
    with pytest.raises(RuntimeError, match="limit"):
        pyzarlib.join_archive_bytes(
            original, "00000001", "00000002",
            limits={**limits, "max_memory_kib": 0}, password=b"old", new_password=b"new",
        )
    with pytest.raises(ValueError, match="max_blocks"):
        pyzarlib.join_archive_bytes(original, "00000001", "00000002",
                                    limits={k: v for k, v in limits.items() if k != "max_blocks"})
    assert archive.read_bytes() == original


def test_progress_cancellation_and_callback_errors(tmp_path: Path) -> None:
    source, archive = tmp_path / "input", tmp_path / "archive.zar"
    source.write_bytes(b"content")
    events = []
    pyzarlib.create_archive(archive, [source], on_progress=lambda *event: events.append(event))
    assert any(event[0] in ("advance", "start_phase", "total") for event in events)
    with pytest.raises(RuntimeError, match="cancel"):
        pyzarlib.check_archive(archive, is_cancelled=lambda: True)
    with pytest.raises(TypeError, match="must return a bool"):
        pyzarlib.check_archive(archive, is_cancelled=lambda: 1)
    before = archive.read_bytes()
    with pytest.raises(RuntimeError, match="cancel"):
        pyzarlib.add_archive(archive, [source], is_cancelled=lambda: True)
    assert archive.read_bytes() == before

    def fail(*args):
        raise ValueError("callback failed intentionally")

    with pytest.raises(ValueError, match="callback failed intentionally"):
        pyzarlib.check_archive(archive, on_progress=fail)
    with pytest.raises(TypeError, match="callable"):
        pyzarlib.check_archive(archive, on_progress=42)


def test_interactive_overwrite_callback(tmp_path: Path) -> None:
    source, archive = tmp_path / "input", tmp_path / "archive.zar"
    destination = tmp_path / "out"
    destination.mkdir()
    source.write_bytes(b"new")
    (destination / "input").write_bytes(b"old")
    pyzarlib.create_archive(archive, [source])
    prompts = []

    def decide(prompt):
        prompts.append(prompt)
        return "no"

    pyzarlib.extract_archive(archive, destination, existing="ask", confirm_overwrite=decide)
    assert prompts and (destination / "input").read_bytes() == b"old"
    pyzarlib.extract_archive(
        archive, destination, existing="ask", confirm_overwrite=lambda _: "yes",
        from_commit="00000001",
    )
    assert (destination / "input").read_bytes() == b"new"
    with pytest.raises(ValueError, match="yes, no, always, or never"):
        pyzarlib.extract_archive(
            archive, destination, existing="ask", confirm_overwrite=lambda _: "invalid"
        )


def test_cancel_remove_and_join_before_commit(tmp_path: Path) -> None:
    first, second = tmp_path / "first", tmp_path / "second"
    archive = tmp_path / "archive.zar"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    pyzarlib.create_archive(archive, [first])
    pyzarlib.add_archive(archive, [second])
    before = archive.read_bytes()

    for operation in ("remove", "join"):
        cancelled = False

        def progress(kind, _message, _value):
            nonlocal cancelled
            if kind == "advance":
                cancelled = True

        with pytest.raises(RuntimeError, match="cancel"):
            if operation == "remove":
                pyzarlib.remove_archive(
                    archive, ["first"], on_progress=progress, is_cancelled=lambda: cancelled
                )
            else:
                pyzarlib.join_archive(
                    archive, "00000001", "00000002",
                    on_progress=progress, is_cancelled=lambda: cancelled,
                )
        assert archive.read_bytes() == before


def test_extract_frame_validation_options(tmp_path: Path) -> None:
    first, second = tmp_path / "first", tmp_path / "second"
    archive = tmp_path / "archive.zar"
    first.write_bytes(b"a" * 70_000)
    second.write_bytes(b"b" * 70_000)
    pyzarlib.create_archive(archive, [first, second], block_size=64 * 1024)
    data = bytearray(archive.read_bytes())
    # The first block frame follows the container header and initial offset.
    block_offset = 12 + 8
    block_index = int.from_bytes(data[block_offset + 8:block_offset + 12], "little")
    entries = pyzarlib.list_archive(archive)
    selected_path = next(
        entry["path"] for entry in entries if block_index not in entry["block_indices"]
    )
    data[block_offset + 6:block_offset + 8] = b"\x01\x00"
    archive.write_bytes(data)
    for selected_commits in (False, True):
        destination = tmp_path / str(selected_commits)
        options = {
            "from_commit": "00000001" if selected_commits else None,
            "include_files": [selected_path],
        }
        with pytest.raises(RuntimeError):
            pyzarlib.extract_archive(archive, destination, **options)
        pyzarlib.extract_archive(
            archive, destination, **options,
            skip_unselected_frame_validation=True, validate_on_read=False,
        )
        assert (destination / selected_path).read_bytes() == (tmp_path / selected_path).read_bytes()


def test_detailed_inspection(tmp_path: Path) -> None:
    first, duplicate = tmp_path / "first", tmp_path / "duplicate"
    archive, overlay = tmp_path / "archive.zar", tmp_path / "overlay.zar"
    first.write_bytes(b"same contents")
    duplicate.write_bytes(b"same contents")
    pyzarlib.create_archive(archive, [first], save_modification_time=True)
    pyzarlib.add_archive(archive, [duplicate])
    assert "details" not in pyzarlib.list_archive(archive)[0]
    entries = {item["path"]: item for item in pyzarlib.list_archive(archive, details=True)}
    details = entries["first"]["details"]
    assert isinstance(details["modified_unix_millis"], int)
    assert details["compressed_size"] >= 0
    assert details["compression_ratio"] > 0
    assert entries["duplicate"]["source_commit"] == "00000001"
    assert entries["duplicate"]["details"]["compressed_size"] is None
    assert [entry["path"] for entry in pyzarlib.list_archive(
        archive, from_commit="00000002", to="00000002", details=True
    )] == ["duplicate"]
    commits = pyzarlib.info_archive(archive, include_blocks=True)
    assert isinstance(commits[0]["created_unix_millis"], int)
    assert "user" in commits[0]
    assert commits[0]["header_changes"]["files_added_or_updated"] == 1
    assert commits[0]["details"]["entry_metadata"]["modification_times"] == 1
    assert commits[0]["details"]["header_changes"] == commits[0]["header_changes"]
    assert commits[0]["blocks"][0]["file_count"] == 1
    assert commits[1]["cross_commit_references"][0]["source_commit"] == "00000001"
    assert "blocks" not in pyzarlib.info_archive(archive)[0]
    pyzarlib.create_overlay_archive(archive, overlay)
    assert pyzarlib.list_archive_with_overlay(archive, overlay, details=True) == list(entries.values())


def test_detailed_inspection_locked_header(tmp_path: Path) -> None:
    source, archive = tmp_path / "secret", tmp_path / "secret.zar"
    source.write_bytes(b"secret")
    pyzarlib.create_archive(archive, [source], password=b"\xffsecret")
    info = pyzarlib.info_archive(archive, include_blocks=True)[0]
    assert info["header_changes"] is None
    assert info["details"] is None
    assert info["created_unix_millis"] is None
    assert info["cross_commit_references"] is None
    assert info["blocks"][0]["file_count"] is None
    assert info["blocks"][0]["file_groups"] is None
    with pytest.raises(RuntimeError):
        pyzarlib.list_archive(archive, details=True)
    assert pyzarlib.list_archive(archive, details=True, password=b"\xffsecret")[0]["details"]["compressed_size"] is not None


def test_info_entry_metadata_counts(tmp_path: Path) -> None:
    archive = tmp_path / "metadata.zar"
    with archive.open("w+b") as output:
        pyzarlib.create_archive_from_streams(
            output, [("file", io.BytesIO(b"content"))], directories=["empty"],
            entry_metadata=[
                {"path": "file", "platform": "unix", "owner": 42, "permissions": 0o644,
                 "modified_unix_millis": 1, "created_unix_millis": 2, "accessed_unix_millis": 3},
                {"path": "empty", "platform": "unix", "group": 43, "permissions": 0o700,
                 "modified_unix_millis": 4},
            ],
        )
    expected = {
        "owner": 1, "group": 1, "permissions": 2, "modification_times": 2,
        "creation_times": 1, "access_times": 1,
    }
    assert pyzarlib.info_archive(archive)[0]["details"] is None
    assert pyzarlib.info_archive(archive, verbose=True)[0]["details"]["entry_metadata"] == expected
    assert pyzarlib.info_archive(archive, include_blocks=True)[0]["details"]["entry_metadata"] == expected


def test_encrypted_remove_and_join_with_binary_passwords(tmp_path: Path) -> None:
    first, second = tmp_path / "first", tmp_path / "second"
    archive = tmp_path / "archive.zar"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    pyzarlib.create_archive(archive, [first], password=b"\xffold")
    pyzarlib.add_archive(archive, [second], password=b"\xffold")
    before = archive.read_bytes()
    with pytest.raises(RuntimeError):
        pyzarlib.remove_archive(archive, ["first"], password=b"wrong")
    assert archive.read_bytes() == before
    pyzarlib.remove_archive(
        archive, ["first"], password=b"\xfecurrent",
        passwords={"00000001": b"\xffold", "00000002": b"\xffold"},
    )
    passwords = {"00000001": b"\xffold", "00000002": b"\xffold", "00000003": b"\xfecurrent"}
    assert [entry["path"] for entry in pyzarlib.list_archive(archive, passwords=passwords)] == ["second"]
    pyzarlib.join_archive(archive, "00000001", "00000003", passwords=passwords, new_password=b"\xfdjoined")
    assert pyzarlib.extract_archive_to_memory(archive, password=b"\xfdjoined") == {"second": b"second"}
    with pytest.raises(RuntimeError):
        pyzarlib.list_archive(archive, password=b"\xffold")


def test_change_encryption_only_rewrites_encrypted_commits(tmp_path: Path) -> None:
    first, second = tmp_path / "first", tmp_path / "second"
    archive, output = tmp_path / "archive.zar", tmp_path / "output.zar"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    pyzarlib.create_archive(archive, [first])
    pyzarlib.add_archive(archive, [second], password=b"\xffold")
    original = archive.read_bytes()
    with pytest.raises(RuntimeError):
        pyzarlib.change_encryption_for_commits(archive, "00000001", "00000002", b"\xfenew", strict=True)
    assert archive.read_bytes() == original
    pyzarlib.change_encryption_for_commits(
        archive, "00000001", "00000002", b"\xfenew",
        password=b"\xffold", output=output, strict=True,
    )
    assert archive.read_bytes() == original
    info = pyzarlib.info_archive(output, password=b"\xfenew")
    assert [commit["header_encrypted"] for commit in info] == [False, True]
    assert pyzarlib.extract_archive_to_memory(output, password=b"\xfenew") == {
        "first": b"first", "second": b"second",
    }


def test_overlay_workflow(tmp_path: Path) -> None:
    original = tmp_path / "original"
    added = tmp_path / "added"
    base = tmp_path / "base.zar"
    overlay = tmp_path / "overlay.zar"
    combined = tmp_path / "combined.zar"
    original.write_bytes(b"base")
    added.write_bytes(b"overlay")
    pyzarlib.create_archive(base, [original])
    pyzarlib.update_custom_metadata(base, set={"project": "base", "old": 1})
    base_bytes = base.read_bytes()
    pyzarlib.create_overlay_archive(base, overlay)
    pyzarlib.add_overlay(base, overlay, [added], folder="sub", commit_name="addition")
    assert "sub/added" in {entry["path"] for entry in pyzarlib.list_archive_with_overlay(base, overlay)}
    pyzarlib.remove_overlay_entries(base, overlay, ["original"])
    pyzarlib.update_overlay_custom_metadata(base, overlay, set={"project": "overlay"}, remove=["old"])
    assert pyzarlib.read_custom_metadata_with_overlay(base, overlay) == {"project": "overlay"}
    entries = pyzarlib.list_archive_with_overlay(base, overlay)
    assert "original" not in {entry["path"] for entry in entries}
    assert "original" in {entry["path"] for entry in pyzarlib.list_archive_with_overlay(base, overlay, to="00000001")}
    with pytest.raises(ValueError):
        pyzarlib.remove_overlay_entries(base, overlay, ["../invalid"])
    pyzarlib.combine_archives(base, overlay, combined)
    assert pyzarlib.list_archive(combined) == entries
    assert base.read_bytes() == base_bytes
    with pytest.raises(RuntimeError):
        pyzarlib.combine_archives(base, overlay, combined)


def test_overlay_encrypted_history_accepts_binary_passwords(tmp_path: Path) -> None:
    first = tmp_path / "first"
    second = tmp_path / "second"
    base = tmp_path / "base.zar"
    overlay = tmp_path / "overlay.zar"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    pyzarlib.create_archive(base, [first], password=b"\xffbase")
    pyzarlib.create_overlay_archive(base, overlay)
    history = {"00000001": b"\xffbase"}
    pyzarlib.add_overlay(base, overlay, [second], password=b"\xfeoverlay", passwords=history)
    pyzarlib.remove_overlay_entries(base, overlay, ["first"], password=b"\xfeoverlay", passwords=history)
    entries = pyzarlib.list_archive_with_overlay(
        base, overlay, passwords={"00000001": b"\xffbase", "00000002": b"\xfeoverlay", "00000003": b"\xfeoverlay"}
    )
    assert [entry["path"] for entry in entries] == ["second"]
    with pytest.raises(RuntimeError):
        pyzarlib.list_archive_with_overlay(base, overlay, password=b"wrong")


def test_commit_details_create_update_remove(tmp_path: Path) -> None:
    source = tmp_path / "input.txt"
    archive = tmp_path / "details.zar"
    source.write_text("data")
    pyzarlib.create_archive(archive, [source], commit_name="first", commit_description="initial")
    assert pyzarlib.info_archive(archive)[0]["name"] == "first"
    pyzarlib.update_commit_details(archive, "00000001", name="changed", remove_description=True)
    info = pyzarlib.info_archive(archive)[0]
    assert info["name"] == "changed"
    assert info["description"] is None
    with pytest.raises(ValueError):
        pyzarlib.update_commit_details(archive, "00000001", name="x", remove_name=True)


def test_commit_selection_for_list_and_extraction(tmp_path: Path) -> None:
    first = tmp_path / "first"
    second = tmp_path / "second"
    archive = tmp_path / "archive.zar"
    first.write_bytes(b"same")
    second.write_bytes(b"same")
    pyzarlib.create_archive(archive, [first], commit_name="first")
    pyzarlib.add_archive(archive, [second], commit_name="backup_1")
    for index, selection in enumerate((
        {"from_commit": "00000002", "to": "00000002"},
        {"commit_names": ["backup_*"]},
    )):
        assert [entry["path"] for entry in pyzarlib.list_archive(archive, **selection)] == ["second"]
        assert pyzarlib.extract_archive_to_memory(archive, **selection) == {"second": b"same"}
        destination = tmp_path / str(index)
        pyzarlib.extract_archive(archive, destination, **selection)
        assert (destination / "second").read_bytes() == b"same"
        assert not (destination / "first").exists()
    with pytest.raises(RuntimeError):
        pyzarlib.list_archive(archive, from_commit="00000001", commit_names=["*"])


def test_diff_archive_returns_directional_size_maps(tmp_path: Path) -> None:
    source = tmp_path / "input.txt"
    archive = tmp_path / "diff.zar"
    source.write_bytes(b"old")
    pyzarlib.create_archive(archive, [source])
    source.write_bytes(b"newer")
    pyzarlib.add_archive(archive, [source])
    assert pyzarlib.diff_archive(archive, "00000001", "00000002") == {
        "added": {},
        "removed": {},
        "changed": {"input.txt": {"old_size": 3, "new_size": 5}},
    }
    assert pyzarlib.diff_archive(archive, "00000002", "00000001")["changed"] == {
        "input.txt": {"old_size": 5, "new_size": 3}
    }
    with pytest.raises(RuntimeError):
        pyzarlib.diff_archive(archive, "00000001", "ffffffff")


def test_grep_preserves_bytes_and_context(tmp_path: Path) -> None:
    source = tmp_path / "input.txt"
    source.write_bytes(b"before\n\xffmatch\nafter\n")
    archive = tmp_path / "grep.zar"
    pyzarlib.create_archive(archive, [source])
    assert pyzarlib.grep_archive(archive, "*.txt", "match", before=1, after=1) == [
        {"path": "input.txt", "lines": [
            {"line_number": 1, "bytes": b"before", "is_match": False},
            {"line_number": 2, "bytes": b"\xffmatch", "is_match": True},
            {"line_number": 3, "bytes": b"after", "is_match": False},
        ]}
    ]
    assert pyzarlib.grep_archive(archive, "*.bin", "match") == []
    with pytest.raises(RuntimeError):
        pyzarlib.grep_archive(archive, "*", "(")

    encrypted = tmp_path / "encrypted.zar"
    pyzarlib.create_archive(encrypted, [source], password=b"secret")
    with pytest.raises(RuntimeError):
        pyzarlib.grep_archive(encrypted, "*", "match")
    assert pyzarlib.grep_archive(
        encrypted, "*", "match", passwords={"00000001": b"secret"}
    )[0]["lines"][0]["bytes"] == b"\xffmatch"


def test_cross_commit_references_and_info_counts(tmp_path: Path) -> None:
    first = tmp_path / "first.txt"
    duplicate = tmp_path / "duplicate.txt"
    first.write_bytes(b"identical content")
    duplicate.write_bytes(b"identical content")
    archive = tmp_path / "archive.zar"
    pyzarlib.create_archive(archive, [first])
    pyzarlib.add_archive(archive, [duplicate])
    assert pyzarlib.cross_commit_references(archive) == [
        {"referencing_commit": "00000002", "source_commit": "00000001", "path": "duplicate.txt"}
    ]
    assert [commit["cross_commit_reference_count"] for commit in pyzarlib.info_archive(archive)] == [0, 1]


def test_timestamp_keyword_options(tmp_path: Path) -> None:
    first = tmp_path / "first.txt"
    second = tmp_path / "second.txt"
    first.write_text("first", encoding="utf-8")
    second.write_text("second", encoding="utf-8")
    archive = tmp_path / "timestamps.zar"
    pyzarlib.create_archive(archive, [first], save_modification_time=True, save_access_time=True)
    pyzarlib.add_archive(archive, [second], save_modification_time=True, save_access_time=True)
    with pytest.raises(TypeError):
        pyzarlib.create_archive(tmp_path / "old.zar", [first], save_dates=True)
    assert len(pyzarlib.info_archive(archive)) == 2
    created_archive = tmp_path / "created.zar"
    try:
        pyzarlib.create_archive(created_archive, [first], save_creation_time=True)
    except RuntimeError as error:
        assert "creation time unavailable" in str(error)
        assert not created_archive.exists()
    else:
        pyzarlib.add_archive(created_archive, [second], save_creation_time=True)


def test_save_user_for_create_add_and_overlay(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("USER", "pyzarlib-test-user")
    first, second, third = (tmp_path / name for name in ("first", "second", "third"))
    for path in (first, second, third):
        path.write_text(path.name, encoding="utf-8")
    archive = tmp_path / "archive.zar"
    default_archive = tmp_path / "default.zar"
    pyzarlib.create_archive(default_archive, [first])
    assert pyzarlib.info_archive(default_archive)[0]["user"] is None
    pyzarlib.create_archive(archive, [first], save_user=True)
    pyzarlib.add_archive(archive, [second])
    pyzarlib.add_archive(archive, [third], save_user=True)
    assert [commit["user"] for commit in pyzarlib.info_archive(archive)] == [
        "pyzarlib-test-user", None, "pyzarlib-test-user"
    ]
    overlay = tmp_path / "overlay.zar"
    pyzarlib.create_overlay_archive(archive, overlay)
    pyzarlib.add_overlay(archive, overlay, [first], save_user=True)
    assert pyzarlib.info_archive(overlay)[-1]["user"] == "pyzarlib-test-user"


def test_extract_strip_top_level(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    destination = tmp_path / "stripped"
    plan = pyzarlib.extract_archive(archive, destination, dry_run=True, strip_top_level=True)
    assert plan["dry_run"] is True
    assert not destination.exists()
    pyzarlib.extract_archive(archive, destination, strip_top_level=True)
    assert (destination / "alpha.txt").read_bytes() == b"alpha contents"
    assert (destination / "nested" / "beta.bin").read_bytes() == bytes(range(128))
    assert not (destination / "input").exists()
    selected = tmp_path / "selected"
    pyzarlib.extract_archive(
        archive, selected, strip_top_level=True, from_commit="00000001",
        include_files=["input/nested/beta.bin"],
    )
    assert (selected / "nested" / "beta.bin").read_bytes() == bytes(range(128))


def create_sample_archive(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    monkeypatch.chdir(tmp_path)
    (tmp_path / "input" / "nested").mkdir(parents=True)
    (tmp_path / "input" / "alpha.txt").write_bytes(b"alpha contents")
    (tmp_path / "input" / "nested" / "beta.bin").write_bytes(bytes(range(128)))
    (tmp_path / "input" / "empty.txt").write_bytes(b"")
    archive = tmp_path / "sample.zar"
    pyzarlib.create_archive(
        archive,
        [Path("input")],
        block_size=64 * 1024,
    )
    return archive


def test_create_list_check_and_extract_round_trip(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)

    entries = {entry["path"]: entry for entry in pyzarlib.list_archive(archive)}
    assert entries["input/alpha.txt"]["type"] == "file"
    assert entries["input/alpha.txt"]["size"] == len(b"alpha contents")
    assert entries["input/nested"]["type"] == "directory"
    assert entries["input/empty.txt"]["size"] == 0

    report = pyzarlib.check_archive(archive)
    assert report["commits"] == 1
    assert report["logical_state_readable"] is True
    assert report["encrypted_blocks"] == 0
    assert len(pyzarlib.info_archive(archive)) == 1

    plan = pyzarlib.extract_archive(archive, tmp_path / "dry", dry_run=True)
    assert plan["dry_run"] is True
    assert {Path(item["path"]).name for item in plan["files"]} == {
        "alpha.txt",
        "beta.bin",
        "empty.txt",
    }
    assert not (tmp_path / "dry").exists()

    destination = tmp_path / "restored"
    pyzarlib.extract_archive(archive, destination)
    assert (destination / "input" / "alpha.txt").read_bytes() == b"alpha contents"
    assert (destination / "input" / "nested" / "beta.bin").read_bytes() == bytes(
        range(128)
    )
    assert (destination / "input" / "empty.txt").read_bytes() == b""


def test_create_rejects_invalid_encoding_options(tmp_path: Path) -> None:
    source = tmp_path / "source.txt"
    source.write_text("data", encoding="utf-8")

    with pytest.raises(ValueError, match="block_size"):
        pyzarlib.create_archive(tmp_path / "bad-size.zar", [source], block_size=1)
    with pytest.raises(ValueError, match="compression_level"):
        pyzarlib.create_archive(
            tmp_path / "bad-level.zar",
            [source],
            compression_level=23,
        )


def test_create_overwrite_and_input_filters(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(tmp_path)
    source = tmp_path / "input"
    source.mkdir()
    (source / "keep.txt").write_text("keep", encoding="utf-8")
    (source / "drop.bin").write_bytes(b"drop")
    archive = tmp_path / "filtered.zar"

    pyzarlib.create_archive(
        archive,
        [Path("input")],
        include_files=["*.txt"],
        block_size=64 * 1024,
    )
    assert {entry["path"] for entry in pyzarlib.list_archive(archive)} == {
        "input",
        "input/keep.txt",
    }

    with pytest.raises(RuntimeError):
        pyzarlib.create_archive(archive, [Path("input")], block_size=64 * 1024)
    pyzarlib.create_archive(
        archive,
        [Path("input")],
        overwrite=True,
        block_size=64 * 1024,
    )
    assert {entry["path"] for entry in pyzarlib.list_archive(archive)} == {
        "input",
        "input/keep.txt",
        "input/drop.bin",
    }


def test_add_replaces_files_and_remove_tombstones(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    replacement = tmp_path / "input" / "alpha.txt"
    replacement.write_bytes(b"replaced")
    added = tmp_path / "input" / "nested" / "new.txt"
    added.write_bytes(b"new")

    pyzarlib.add_archive(archive, [Path("input/alpha.txt"), Path("input/nested/new.txt")])
    assert pyzarlib.extract_archive_to_memory(archive)["input/alpha.txt"] == b"replaced"
    assert pyzarlib.extract_archive_to_memory(archive)["input/nested/new.txt"] == b"new"

    pyzarlib.remove_archive(archive, ["input/nested"])
    paths = {entry["path"] for entry in pyzarlib.list_archive(archive)}
    assert "input/nested" not in paths
    assert "input/nested/beta.bin" not in paths
    assert "input/nested/new.txt" not in paths
    assert pyzarlib.check_archive(archive)["commits"] == 3


def test_undo_removes_trailing_commits_but_retains_first(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    added = tmp_path / "later.txt"
    added.write_text("later", encoding="utf-8")
    pyzarlib.add_archive(archive, [added])
    assert pyzarlib.check_archive(archive)["commits"] == 2

    pyzarlib.undo_archive(archive, 1)

    assert pyzarlib.check_archive(archive)["commits"] == 1
    assert "input/alpha.txt" in {
        entry["path"] for entry in pyzarlib.list_archive(archive)
    }
    assert "later.txt" not in {
        entry["path"] for entry in pyzarlib.list_archive(archive)
    }
    with pytest.raises(RuntimeError, match="first commit must be retained"):
        pyzarlib.undo_archive(archive, 1)
    with pytest.raises(RuntimeError, match="greater than zero"):
        pyzarlib.undo_archive(archive, 0)


def test_rename_archive_entries_preserves_history_and_rejects_invalid_paths(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    before = archive.read_bytes()
    for renames in ([], [("../input", "new")], [("input/alpha.txt", "/new")]):
        with pytest.raises(ValueError):
            pyzarlib.rename_archive_entries(archive, renames)
        assert archive.read_bytes() == before
    with pytest.raises(RuntimeError):
        pyzarlib.rename_archive_entries(archive, [("missing", "new")])
    assert archive.read_bytes() == before

    pyzarlib.rename_archive_entries(
        archive,
        [("input/alpha.txt", "input/renamed.txt"), ("input/nested", "input/moved")],
    )
    current = pyzarlib.extract_archive_to_memory(archive)
    old = pyzarlib.extract_archive_to_memory(archive, to="00000001")
    assert current["input/renamed.txt"] == old["input/alpha.txt"]
    assert current["input/moved/beta.bin"] == old["input/nested/beta.bin"]
    assert "input/alpha.txt" not in current
    assert pyzarlib.check_archive(archive)["commits"] == 2


def test_rename_archive_entries_with_binary_passwords(tmp_path: Path) -> None:
    archive = tmp_path / "encrypted.zar"
    source = tmp_path / "source"
    source.write_bytes(b"data")
    old_password = b"\x00\xffold"
    new_password = b"\x00\xfenew"
    pyzarlib.create_archive(archive, [source], password=old_password)
    before = archive.read_bytes()
    with pytest.raises(RuntimeError):
        pyzarlib.rename_archive_entries(archive, [("source", "moved")], password=b"bad")
    assert archive.read_bytes() == before
    pyzarlib.rename_archive_entries(
        archive,
        [("source", "moved")],
        password=new_password,
        passwords={"00000001": old_password},
        aead="chacha20-poly1305",
    )
    assert pyzarlib.extract_archive_to_memory(
        archive, password=new_password, passwords={"00000001": old_password}
    ) == {"moved": b"data"}


def test_overlay_lifecycle_preserves_base_and_compacts(tmp_path: Path) -> None:
    source = tmp_path / "source"
    base = tmp_path / "base.zar"
    overlay = tmp_path / "overlay.zar"
    output = tmp_path / "output.zar"
    source.write_bytes(b"data")
    pyzarlib.create_archive(base, [source])
    original = base.read_bytes()
    pyzarlib.create_overlay_archive(base, overlay)
    before = overlay.read_bytes()
    with pytest.raises(RuntimeError):
        pyzarlib.create_overlay_archive(base, overlay)
    assert overlay.read_bytes() == before
    pyzarlib.rename_archive_entries(overlay, [("source", "moved")], base=base)
    pyzarlib.rename_archive_entries(overlay, [("moved", "final")], base=base)
    output.write_bytes(b"old destination")
    saved_id = pyzarlib.save_overlay_archive(base, overlay, output)
    assert len(pyzarlib.info_archive(output)) == 2
    assert pyzarlib.info_archive(output)[-1]["id"] == saved_id
    assert pyzarlib.extract_archive_to_memory(output) == {"final": b"data"}
    assert base.read_bytes() == original


@pytest.mark.parametrize("secret", [b"", b"\x00\xffsecret"])
def test_overlay_save_requires_encryption_and_supports_binary_passwords(tmp_path: Path, secret: bytes) -> None:
    source = tmp_path / "source"
    base = tmp_path / "base.zar"
    overlay = tmp_path / "overlay.zar"
    output = tmp_path / "output.zar"
    source.write_bytes(b"data")
    pyzarlib.create_archive(base, [source])
    pyzarlib.create_overlay_archive(base, overlay)
    pyzarlib.rename_archive_entries(
        overlay, [("source", "moved")], base=base, password=secret, encryption_scope="header"
    )
    output.write_bytes(b"preserved")
    with pytest.raises(RuntimeError, match="encrypted output"):
        pyzarlib.save_overlay_archive(base, overlay, output, passwords={"00000002": secret})
    assert output.read_bytes() == b"preserved"
    with pytest.raises(RuntimeError, match="protect"):
        pyzarlib.save_overlay_archive(base, overlay, output, password=secret, encryption_scope="data")
    assert output.read_bytes() == b"preserved"
    with pytest.raises(ValueError):
        pyzarlib.save_overlay_archive(base, overlay, output, block_size=1)
    assert output.read_bytes() == b"preserved"
    if not secret:
        with pytest.raises(RuntimeError, match="password must not be empty"):
            pyzarlib.save_overlay_archive(base, overlay, output, password=secret, encryption_scope="header")
        assert output.read_bytes() == b"preserved"
        return
    output_password = b"\xffoutput"
    saved_id = pyzarlib.save_overlay_archive(
        base, overlay, output, password=output_password, passwords={"00000002": secret},
        aead="chacha20-poly1305", encryption_scope="header"
    )
    assert pyzarlib.info_archive(output, password=output_password)[-1]["id"] == saved_id
    assert pyzarlib.extract_archive_to_memory(output, password=output_password) == {"moved": b"data"}


def test_remove_selected_commits_to_output(tmp_path: Path) -> None:
    first = tmp_path / "first"
    second = tmp_path / "second"
    archive = tmp_path / "source.zar"
    output = tmp_path / "output.zar"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    pyzarlib.create_archive(archive, [first])
    pyzarlib.add_archive(archive, [second])
    assert pyzarlib.remove_archive_commits(archive, ["00000002"], output=output)
    assert pyzarlib.check_archive(archive)["commits"] == 2
    assert pyzarlib.check_archive(output)["commits"] == 1
    with pytest.raises(RuntimeError):
        pyzarlib.remove_archive_commits(archive, ["bad"])


def test_add_and_remove_failures_leave_archive_unchanged(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    before = archive.read_bytes()
    added = tmp_path / "extra.txt"
    added.write_text("extra", encoding="utf-8")

    with pytest.raises(RuntimeError):
        pyzarlib.remove_archive(archive, ["not-in-archive"])
    assert archive.read_bytes() == before

    encrypted = tmp_path / "encrypted.zar"
    pyzarlib.create_archive(
        encrypted,
        [Path("input/alpha.txt")],
        password=b"secret",
        block_size=64 * 1024,
    )
    encrypted_before = encrypted.read_bytes()
    with pytest.raises(RuntimeError):
        pyzarlib.add_archive(encrypted, [added])
    assert encrypted.read_bytes() == encrypted_before


def test_list_and_extract_stop_at_selected_commit(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    original_commit = pyzarlib.info_archive(archive)[0]["id"]
    new_file = tmp_path / "input" / "later.txt"
    new_file.write_text("later", encoding="utf-8")
    pyzarlib.add_archive(archive, [Path("input/later.txt")])

    assert "input/later.txt" not in {
        entry["path"] for entry in pyzarlib.list_archive(archive, to=original_commit)
    }
    plan = pyzarlib.extract_archive(
        archive,
        tmp_path / "to",
        to=original_commit,
        dry_run=True,
    )
    assert "later.txt" not in {Path(item["path"]).name for item in plan["files"]}

    with pytest.raises(RuntimeError, match="not found"):
        pyzarlib.list_archive(archive, to="ffffffff")


def test_join_compacts_selected_range_and_preserves_suffix(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    first = pyzarlib.info_archive(archive)[0]["id"]
    added_one = tmp_path / "input" / "one.txt"
    added_one.write_text("one", encoding="utf-8")
    pyzarlib.add_archive(archive, [Path("input/one.txt")])
    added_two = tmp_path / "input" / "two.txt"
    added_two.write_text("two", encoding="utf-8")
    pyzarlib.add_archive(archive, [Path("input/two.txt")])
    before = pyzarlib.info_archive(archive)
    to_id = before[1]["id"]
    suffix_id = before[2]["id"]

    pyzarlib.join_archive(archive, first, to_id)

    after = pyzarlib.info_archive(archive)
    assert len(after) == 2
    assert after[-1]["id"] == suffix_id
    assert {entry["path"] for entry in pyzarlib.list_archive(archive)} >= {
        "input/one.txt",
        "input/two.txt",
    }
    assert pyzarlib.check_archive(archive)["commits"] == 2


def test_extract_existing_file_policies_and_filters(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    destination = tmp_path / "existing"
    target = destination / "input" / "alpha.txt"
    target.parent.mkdir(parents=True)
    target.write_bytes(b"keep existing")

    with pytest.raises(RuntimeError, match="already exists"):
        pyzarlib.extract_archive(archive, destination)
    assert target.read_bytes() == b"keep existing"

    pyzarlib.extract_archive(archive, destination, existing="skip")
    assert target.read_bytes() == b"keep existing"
    pyzarlib.extract_archive(archive, destination, existing="overwrite")
    assert target.read_bytes() == b"alpha contents"

    filtered = pyzarlib.extract_archive(
        archive,
        tmp_path / "filtered-out",
        dry_run=True,
        include_files=["*.txt"],
    )
    assert {Path(item["path"]).name for item in filtered["files"]} == {
        "alpha.txt",
        "empty.txt",
    }


def test_memory_extraction_returns_full_files_and_slices(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    archive = create_sample_archive(tmp_path, monkeypatch)
    full = pyzarlib.extract_archive_to_memory(archive)
    assert full["input/alpha.txt"] == b"alpha contents"
    assert full["input/nested/beta.bin"] == bytes(range(128))
    assert full["input/empty.txt"] == b""

    sliced = pyzarlib.extract_archive_to_memory(
        archive,
        offset=13,
        size_limit=20,
    )
    assert sliced["input/alpha.txt"] == b"s"
    assert sliced["input/nested/beta.bin"] == bytes(range(13, 33))
    assert sliced["input/empty.txt"] == b""

    beyond_end = pyzarlib.extract_archive_to_memory(
        archive,
        offset=1000,
    )
    assert beyond_end == {
        "input/alpha.txt": b"",
        "input/nested/beta.bin": b"",
        "input/empty.txt": b"",
    }

    filtered = pyzarlib.extract_archive_to_memory(
        archive,
        include_files=["*.txt"],
        exclude_files=["input/empty.txt"],
    )
    assert filtered == {"input/alpha.txt": b"alpha contents"}


def test_encrypted_archive_operations_authenticate_password(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    create_sample_archive(tmp_path, monkeypatch)
    encrypted = tmp_path / "encrypted.zar"
    pyzarlib.create_archive(
        encrypted,
        [Path("input/alpha.txt")],
        password=b"correct password",
        block_size=64 * 1024,
    )

    report = pyzarlib.check_archive(encrypted, password=b"correct password")
    assert report["commits"] == 1
    assert pyzarlib.list_archive(encrypted, password=b"correct password")[0]["path"] == (
        "input/alpha.txt"
    )
    assert pyzarlib.extract_archive_to_memory(
        encrypted,
        password=b"correct password",
    ) == {"input/alpha.txt": b"alpha contents"}

    with pytest.raises(RuntimeError):
        pyzarlib.check_archive(encrypted, password=b"wrong password")
    locked = tmp_path / "locked"
    plan = pyzarlib.extract_archive(encrypted, locked)
    assert plan["files"] == []
    with pytest.raises(RuntimeError, match="password required to list selected commit headers"):
        pyzarlib.list_archive(encrypted)
    assert pyzarlib.extract_archive_to_memory(encrypted) == {}
    assert not (locked / "input" / "alpha.txt").exists()

    (tmp_path / "visible.txt").write_bytes(b"visible")
    pyzarlib.add_archive(
        encrypted,
        [Path("visible.txt")],
        passwords={"00000001": b"correct password"},
        block_size=64 * 1024,
    )
    assert pyzarlib.extract_archive_to_memory(encrypted) == {
        "visible.txt": b"visible"
    }
    partial = tmp_path / "partial"
    plan = pyzarlib.extract_archive(encrypted, partial)
    assert {Path(item["path"]).name for item in plan["files"]} == {"visible.txt"}
    assert (partial / "visible.txt").read_bytes() == b"visible"
    assert not (partial / "input" / "alpha.txt").exists()
    assert pyzarlib.extract_archive_to_memory(
        encrypted, passwords={"00000001": b"correct password"}
    ) == {"input/alpha.txt": b"alpha contents", "visible.txt": b"visible"}


@pytest.mark.parametrize("aead", ["aes-256-gcm", "chacha20-poly1305"])
def test_selected_aead_can_create_check_and_extract(
    tmp_path: Path, aead: str
) -> None:
    source = tmp_path / "source.txt"
    source.write_bytes(b"encrypted example")
    archive = tmp_path / f"{aead}.zar"
    password = b"sample-password"

    result = pyzarlib.create_archive(
        archive,
        [source],
        password=password,
        aead=aead,
        block_size=64 * 1024,
    )
    assert result["aead"] == aead
    assert pyzarlib.check_archive(archive, password=password)["commits"] == 1
    assert pyzarlib.list_archive(archive, password=password)[0]["path"] == "source.txt"
    assert pyzarlib.extract_archive_to_memory(
        archive,
        password=password,
    ) == {"source.txt": b"encrypted example"}

    destination = tmp_path / "restored"
    pyzarlib.extract_archive(
        archive,
        destination,
        password=password,
    )
    assert (destination / "source.txt").read_bytes() == b"encrypted example"

def test_commits_accept_individual_passwords_and_data_only_headers(tmp_path: Path) -> None:
    first = tmp_path / "first.txt"
    second = tmp_path / "second.txt"
    first.write_bytes(b"first")
    second.write_bytes(b"second")
    archive = tmp_path / "mixed.zar"

    pyzarlib.create_archive(
        archive,
        [first],
        password=b"first-password",
        encryption_scope="data",
        block_size=64 * 1024,
    )
    info = pyzarlib.info_archive(archive)
    assert info[0]["id"] == "00000001"
    assert info[0]["header_encrypted"] is False
    assert info[0]["data_encrypted"] is True
    assert info[0]["encryption_algorithm"] == "aes-256-gcm"

    pyzarlib.add_archive(
        archive,
        [second],
        password=b"second-password",
        aead="chacha20-poly1305",
        passwords={"00000001": b"first-password"},
        block_size=64 * 1024,
    )
    commit_passwords = {
        "00000001": b"first-password",
        "00000002": b"second-password",
    }
    assert len(pyzarlib.list_archive(archive, passwords=commit_passwords)) == 2
    assert pyzarlib.extract_archive_to_memory(
        archive, passwords=commit_passwords
    ) == {"first.txt": b"first", "second.txt": b"second"}
    with pytest.raises(RuntimeError):
        pyzarlib.extract_archive_to_memory(archive, password=b"first-password")


def test_encrypt_and_decrypt_selected_commits(tmp_path: Path) -> None:
    source = tmp_path / "source.txt"
    source.write_bytes(b"transform me")
    archive = tmp_path / "source.zar"
    output = tmp_path / "transformed.zar"
    pyzarlib.create_archive(archive, [source], block_size=64 * 1024)
    commit_id = pyzarlib.info_archive(archive)[0]["id"]

    pyzarlib.encrypt_archive_commits(
        archive,
        commit_id,
        commit_id,
        b"old-password",
        encryption_scope="header",
    )
    pyzarlib.encrypt_archive_commits(
        archive,
        commit_id,
        commit_id,
        b"new-password",
        output=output,
        aead="chacha20-poly1305",
        encryption_scope="header-and-data",
        passwords={commit_id: b"old-password"},
        strict=True,
    )
    transformed = pyzarlib.info_archive(output)[0]
    assert transformed["header_encrypted"] is True
    assert transformed["data_encrypted"] is True
    assert pyzarlib.extract_archive_to_memory(
        output,
        password=b"new-password",
    ) == {"source.txt": b"transform me"}
    assert pyzarlib.info_archive(archive)[0]["header_encrypted"] is True

    pyzarlib.decrypt_archive_commits(
        output,
        commit_id,
        commit_id,
        password=b"new-password",
        strict=True,
    )
    decrypted = pyzarlib.info_archive(output)[0]
    assert decrypted["header_encrypted"] is False
    assert decrypted["data_encrypted"] is False
    assert pyzarlib.extract_archive_to_memory(output) == {"source.txt": b"transform me"}


def test_extension_is_safe_for_concurrent_python_threads(tmp_path: Path) -> None:
    payloads = [bytes([index]) * (64 * 1024 + index) for index in range(8)]

    def create_check_and_read(index: int, payload: bytes) -> tuple[int, bytes]:
        source = tmp_path / f"thread-{index}.bin"
        archive = tmp_path / f"thread-{index}.zar"
        source.write_bytes(payload)
        pyzarlib.create_archive(archive, [source], block_size=64 * 1024)
        assert pyzarlib.check_archive(archive)["commits"] == 1
        return index, pyzarlib.extract_archive_to_memory(archive)[source.name]

    with ThreadPoolExecutor(max_workers=8) as executor:
        results = list(executor.map(create_check_and_read, range(8), payloads))

    assert results == list(enumerate(payloads))


def test_free_threaded_interpreter_keeps_gil_disabled() -> None:
    if sysconfig.get_config_var("Py_GIL_DISABLED") != 1:
        pytest.skip("requires a free-threaded CPython build")
    assert not sys._is_gil_enabled()


def test_custom_metadata_reads_sets_replaces_and_removes_values(
    tmp_path: Path,
) -> None:
    source = tmp_path / "input.txt"
    source.write_text("metadata test", encoding="utf-8")
    archive = tmp_path / "metadata.zar"
    pyzarlib.create_archive(archive, [source])

    assert pyzarlib.read_custom_metadata(archive) == {}
    pyzarlib.update_custom_metadata(
        archive,
        set={"author": "Jane", "revision": 3, "ratio": 1.5},
    )
    assert pyzarlib.read_custom_metadata(archive) == {
        "author": "Jane",
        "revision": 3,
        "ratio": 1.5,
    }

    pyzarlib.update_custom_metadata(
        archive,
        set={"revision": 4},
        remove=["author"],
    )
    assert pyzarlib.read_custom_metadata(archive) == {
        "revision": 4,
        "ratio": 1.5,
    }
    assert len(pyzarlib.info_archive(archive)) == 3

    with pytest.raises(ValueError, match="booleans"):
        pyzarlib.update_custom_metadata(archive, set={"enabled": True})
    with pytest.raises(RuntimeError, match="zar."):
        pyzarlib.update_custom_metadata(archive, set={"zar.internal": "no"})
    with pytest.raises(ValueError, match="finite"):
        pyzarlib.update_custom_metadata(archive, set={"invalid": float("inf")})
