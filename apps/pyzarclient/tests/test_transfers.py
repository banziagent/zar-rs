import io
import os
import socket
import tempfile
import threading
import unittest
from pathlib import Path

from pyzarclient.transfers import (
    ARCHIVE_LIMITS,
    _publish_directory,
    LimitedWriter,
    _resolve_link_target,
    _snapshot,
    _validate_link_target,
    _download_archive_bytes,
    build_upload_archive,
    SocketStream,
)


class TransferTests(unittest.TestCase):
    def test_snapshot_includes_empty_directories_and_special_entries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "empty").mkdir()
            (root / "folder").mkdir()
            (root / "folder" / "data.bin").write_bytes(b"snapshot")
            (root / "link").symlink_to("folder/data.bin")
            expected_entries = {"empty", "folder", "link"}
            source_socket = None
            if os.name != "nt" and hasattr(socket, "AF_UNIX"):
                source_socket = socket.socket(socket.AF_UNIX)
                source_socket.bind(str(root / "unix.sock"))
                expected_entries.add("unix.sock")
            try:
                files, entries, metadata, total = _snapshot(root, [], True)
            finally:
                if source_socket is not None:
                    source_socket.close()

            self.assertEqual(files, [("folder/data.bin", b"snapshot")])
            self.assertEqual(
                {entry["path"] for entry in entries},
                expected_entries,
            )
            if "unix.sock" in expected_entries:
                self.assertIn({"path": "unix.sock", "type": "unix_socket"}, entries)
            self.assertEqual(total, len(b"snapshot"))
            self.assertTrue(metadata)
            self.assertTrue(all(item["path"] for item in metadata))

    def test_snapshot_respects_patterns_but_keeps_required_parent_folders(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "folder").mkdir()
            (root / "folder" / "keep.txt").write_text("keep", encoding="utf-8")
            (root / "folder" / "skip.bin").write_bytes(b"skip")

            files, entries, _, _ = _snapshot(root, ["*.txt"], False)

            self.assertEqual(files, [("folder/keep.txt", b"keep")])
            self.assertEqual(entries, [{"path": "folder", "type": "directory"}])

    def test_symlink_targets_cannot_escape_archive_root(self):
        _validate_link_target("inside/link", "../sibling")
        with self.assertRaises(ValueError):
            _validate_link_target("link", "../outside")
        with self.assertRaises(ValueError):
            _validate_link_target("link", "/absolute")
        self.assertEqual(_resolve_link_target("inside/link", "../target"), "target")

    def test_download_writer_enforces_the_archive_limit_before_writing(self):
        output = io.BytesIO()
        writer = LimitedWriter(output, 3)
        self.assertEqual(writer.write(b"abc"), 3)
        with self.assertRaises(OSError):
            writer.write(b"d")
        self.assertEqual(output.getvalue(), b"abc")

    def test_recoverable_stream_adapters_round_trip_over_a_socket(self):
        try:
            import pyzarlib
        except ImportError:
            self.skipTest("pyzarlib extension is not installed")

        class SocketClient:
            def __init__(self, value):
                self.socket = value

        payload = bytes(range(256)) * 1000
        sender_socket, receiver_socket = socket.socketpair()
        sender = SocketClient(sender_socket)
        receiver = SocketClient(receiver_socket)
        errors = []

        def send():
            try:
                pyzarlib.send_recoverable_stream(
                    io.BytesIO(payload),
                    lambda: SocketStream(sender),
                    max_reconnects=0,
                    reconnect_delay_ms=0,
                )
            except Exception as error:
                errors.append(error)

        thread = threading.Thread(target=send)
        thread.start()
        output = io.BytesIO()
        try:
            pyzarlib.receive_recoverable_stream(
                LimitedWriter(output, len(payload)),
                lambda: SocketStream(receiver),
                max_reconnects=0,
                reconnect_delay_ms=0,
            )
            thread.join(timeout=10)
            self.assertFalse(thread.is_alive())
            self.assertEqual(errors, [])
            self.assertEqual(output.getvalue(), payload)
        finally:
            sender_socket.close()
            receiver_socket.close()
            thread.join(timeout=10)

    def test_directory_publication_does_not_replace_existing_files_without_permission(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            staging = root / "staging"
            destination = root / "destination"
            staging.mkdir()
            destination.mkdir()
            (staging / "file.txt").write_text("new", encoding="utf-8")
            (destination / "file.txt").write_text("old", encoding="utf-8")

            with self.assertRaises(FileExistsError):
                _publish_directory(staging, destination, False)

            self.assertEqual((destination / "file.txt").read_text(encoding="utf-8"), "old")

    def test_directory_publication_rejects_links_to_unselected_entries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            staging = root / "staging"
            destination = root / "destination"
            staging.mkdir()
            destination.mkdir()
            (staging / "link").symlink_to("missing")

            with self.assertRaises(ValueError):
                _publish_directory(staging, destination, False)

            self.assertEqual(list(destination.iterdir()), [])

    def test_directory_publication_retargets_links_to_selected_entries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            staging = root / "staging"
            destination = root / "destination"
            (staging / "nested").mkdir(parents=True)
            destination.mkdir()
            (staging / "nested" / "data.txt").write_text("data", encoding="utf-8")
            (staging / "link").symlink_to("nested/data.txt")

            _publish_directory(staging, destination, False)

            self.assertEqual((destination / "link").readlink().as_posix(), "nested/data.txt")
            self.assertEqual(
                (destination / "link").read_text(encoding="utf-8"),
                "data",
            )

    def test_upload_snapshot_round_trips_through_pyzarlib(self):
        try:
            import pyzarlib
        except ImportError:
            self.skipTest("pyzarlib extension is not installed")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "source"
            source.mkdir()
            (source / "empty").mkdir()
            (source / "file.txt").write_text("contents", encoding="utf-8")
            archive = build_upload_archive(source, [], True)
            archive_path = root / "archive.zar"
            archive_path.write_bytes(archive)
            listing = pyzarlib.list_archive(archive_path)
            self.assertTrue(listing)
            output = root / "output"
            output.mkdir()
            pyzarlib.extract_archive(
                archive_path, output, restore_metadata=True, restore_symlinks=True
            )
            self.assertEqual((output / "file.txt").read_text(encoding="utf-8"), "contents")
            self.assertTrue((output / "empty").is_dir())

    def test_download_postprocessing_applies_commit_details_and_encryption(self):
        try:
            import pyzarlib
        except ImportError:
            self.skipTest("pyzarlib extension is not installed")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "source"
            source.mkdir()
            (source / "file.txt").write_text("contents", encoding="utf-8")
            incoming = root / "incoming.zar"
            incoming.write_bytes(build_upload_archive(source, [], False))
            destination = root / "local.zar"
            password_file = root / "password"
            password_file.write_bytes(b"new-secret")

            _download_archive_bytes(
                incoming,
                destination,
                append=False,
                commit_name="downloaded",
                commit_description="from remote",
                new_password_file=password_file,
                local_archive_password_file=None,
                local_password_for=[],
            )

            password = bytearray(b"new-secret")
            try:
                listing = pyzarlib.list_archive(destination, password=password)
                self.assertTrue(listing)
                commit_ids = pyzarlib.list_commit_ids_bytes(
                    destination.read_bytes(), limits=ARCHIVE_LIMITS
                )
                self.assertEqual(len(commit_ids), 1)
            finally:
                password.clear()

    def test_download_postprocessing_appends_an_encrypted_named_commit(self):
        try:
            import pyzarlib
        except ImportError:
            self.skipTest("pyzarlib extension is not installed")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            original_source = root / "original"
            original_source.mkdir()
            (original_source / "original.txt").write_text("one", encoding="utf-8")
            incoming_source = root / "incoming"
            incoming_source.mkdir()
            (incoming_source / "incoming.txt").write_text("two", encoding="utf-8")
            destination = root / "local.zar"
            destination.write_bytes(build_upload_archive(original_source, [], False))
            incoming = root / "incoming.zar"
            incoming.write_bytes(build_upload_archive(incoming_source, [], False))
            password_file = root / "password"
            password_file.write_bytes(b"new-secret")

            _download_archive_bytes(
                incoming,
                destination,
                append=True,
                commit_name="downloaded",
                commit_description="from remote",
                new_password_file=password_file,
                local_archive_password_file=None,
                local_password_for=[],
            )

            ids = pyzarlib.list_commit_ids_bytes(destination.read_bytes(), limits=ARCHIVE_LIMITS)
            self.assertEqual(len(ids), 2)
            password = bytearray(b"new-secret")
            try:
                listing = pyzarlib.list_archive(
                    destination, password=password, to=ids[-1]
                )
                self.assertTrue(any(entry.get("path") == "incoming.txt" for entry in listing))
            finally:
                password.clear()


if __name__ == "__main__":
    unittest.main()
