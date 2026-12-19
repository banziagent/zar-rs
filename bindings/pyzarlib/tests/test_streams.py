import errno
import io
import queue
import socket
from concurrent.futures import ThreadPoolExecutor

import pytest

import pyzarlib


class ShortReader(io.BytesIO):
    def read(self, size=-1):
        assert 0 < size <= 65536
        return super().read(min(size, 17))


class ShortWriter(io.BytesIO):
    def write(self, data):
        return super().write(data[:11])


def test_stream_roundtrip_with_short_io_and_empty_files():
    payload = bytes(range(256)) * 600
    archive = ShortWriter()
    inputs = [ShortReader(payload), ShortReader(b"")]
    pyzarlib.create_archive_from_streams(
        archive, [("dir/data", inputs[0]), ("empty", inputs[1])], block_size=65536
    )
    for path, expected in [("dir/data", payload), ("empty", b"")]:
        output = ShortWriter()
        assert pyzarlib.extract_file_to_stream(archive, path, output) == len(expected)
        assert output.getvalue() == expected
        assert not output.closed
    assert not archive.closed
    assert all(not stream.closed for stream in inputs)

    empty_archive = io.BytesIO()
    pyzarlib.create_archive_from_streams(empty_archive, [])
    with pytest.raises(RuntimeError, match="not a file"):
        pyzarlib.extract_file_to_stream(empty_archive, "missing", io.BytesIO())


@pytest.mark.parametrize("scope", ["header", "data", "header-and-data"])
@pytest.mark.parametrize("aead", ["aes-256-gcm", "chacha20-poly1305"])
def test_stream_encryption_and_passwords(scope, aead):
    archive = io.BytesIO()
    pyzarlib.create_archive_from_streams(
        archive, [("file", io.BytesIO(b"secret"))],
        password=b"password", encryption_scope=scope, aead=aead
    )
    for kwargs in ({}, {"password": b"wrong"}):
        with pytest.raises(RuntimeError):
            pyzarlib.extract_file_to_stream(archive, "file", io.BytesIO(), **kwargs)
    output = io.BytesIO()
    assert pyzarlib.extract_file_to_stream(
        archive, "file", output, passwords={"00000001": b"password"}, to="00000001"
    ) == 6
    assert output.getvalue() == b"secret"


def test_historical_commit_stream_extraction(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    path = tmp_path / "source"
    archive_path = tmp_path / "archive.zar"
    path.write_bytes(b"old")
    pyzarlib.create_archive(archive_path, [path])
    path.write_bytes(b"new")
    pyzarlib.add_archive(archive_path, [path])
    archived_path = pyzarlib.list_archive(archive_path)[0]["path"]
    with archive_path.open("rb") as archive:
        for commit, expected in [("00000001", b"old"), (None, b"new")]:
            output = io.BytesIO()
            pyzarlib.extract_file_to_stream(archive, archived_path, output, to=commit)
            assert output.getvalue() == expected


def test_stream_creation_is_compatible_with_path_operations(tmp_path):
    archive_path = tmp_path / "streamed.zar"
    with archive_path.open("w+b") as archive:
        pyzarlib.create_archive_from_streams(
            archive, [("folder/file", io.BytesIO(b"payload"))]
        )
    assert pyzarlib.check_archive(archive_path)["commits"] == 1
    assert pyzarlib.extract_archive_to_memory(archive_path)["folder/file"] == b"payload"


def test_stream_creation_with_entries_and_metadata(tmp_path):
    archive_path = tmp_path / "entries.zar"
    with archive_path.open("w+b") as archive:
        pyzarlib.create_archive_from_streams(
            archive, [("file", io.BytesIO(b"payload"))],
            directories=["empty"],
            entries=[
                {"type": "symlink", "path": "link", "target": "file"},
                {"type": "hard_link", "path": "alias", "target": "file"},
                {"type": "named_pipe", "path": "pipe"},
                {"type": "unix_socket", "path": "socket"},
                {"type": "character_device", "path": "char", "major": 1, "minor": 2},
                {"type": "block_device", "path": "block", "major": 3, "minor": 4},
            ],
            entry_metadata=[{
                "path": "empty", "platform": "unix", "owner": 42, "group": 43,
                "permissions": 0o700, "modified_unix_millis": -123,
                "created_unix_millis": 456, "accessed_unix_millis": 789,
            }],
        )
    items = {entry["path"]: entry for entry in pyzarlib.list_archive(archive_path, details=True)}
    assert set(items) == {"file", "empty", "link", "alias", "pipe", "socket", "char", "block"}
    assert items["alias"]["type"] == "file"
    assert items["alias"]["size"] == items["file"]["size"]
    assert items["alias"]["hard_link_group"] == items["file"]["hard_link_group"]
    assert items["socket"]["type"] == "unix_socket"
    assert items["link"]["target"] == "file"
    assert items["char"]["major"] == 1 and items["block"]["minor"] == 4
    details = items["empty"]["details"]
    assert (details["owner"], details["group"], details["permissions"]) == (42, 43, 0o700)
    assert (details["modified_unix_millis"], details["created_unix_millis"],
            details["accessed_unix_millis"]) == (-123, 456, 789)
    with pytest.raises(RuntimeError, match="duplicate"):
        pyzarlib.create_archive_from_streams(io.BytesIO(), [], directories=["dup", "dup"])
    with pytest.raises(ValueError, match="unexpected"):
        pyzarlib.create_archive_from_streams(
            io.BytesIO(), [], entries=[{"type": "named_pipe", "path": "pipe", "target": "bad"}]
        )
    with pytest.raises(RuntimeError, match="metadata"):
        pyzarlib.create_archive_from_streams(
            io.BytesIO(), [], entry_metadata=[{"path": "missing", "platform": "unix"}]
        )
    with pytest.raises(TypeError, match="integer"):
        pyzarlib.create_archive_from_streams(
            io.BytesIO(), [], directories=["empty"],
            entry_metadata=[{"path": "empty", "platform": "unix", "owner": True}]
        )


class MarkerError(Exception):
    pass


@pytest.mark.parametrize("fault", ["partial", "lost_ack", "connect"])
def test_recoverable_stream_reconnects_without_duplicate_output(fault):
    pairs = queue.Queue()
    sockets = []
    sender_connections = 0
    receiver_connections = 0

    class Transport:
        def __init__(self, sock, fault=None):
            self.sock = sock
            self.fault = fault
            self.writes = 0

        def read(self, size):
            result = self.sock.recv(size)
            if self.fault == "lost_ack" and result:
                self.sock.close()
                self.fault = None
                raise ConnectionResetError("lost acknowledgement")
            return result

        def write(self, data):
            self.writes += 1
            if self.fault == "partial" and self.writes > 1:
                if self.writes == 2:
                    return self.sock.send(data[:20])
                self.sock.close()
                self.fault = None
                raise ConnectionResetError("partial block")
            return self.sock.send(data)

        def flush(self):
            pass

    def connect_sender():
        nonlocal sender_connections
        sender_connections += 1
        if fault == "connect" and sender_connections == 1:
            raise ConnectionRefusedError("temporary")
        left, right = socket.socketpair()
        for sock in (left, right):
            sock.settimeout(3)
            sockets.append(sock)
        pairs.put(right)
        return Transport(left, fault if sender_connections == 1 else None)

    def connect_receiver():
        nonlocal receiver_connections
        receiver_connections += 1
        return Transport(pairs.get(timeout=3))

    payload = bytes(range(251)) * 4300
    output = io.BytesIO()
    try:
        with ThreadPoolExecutor(max_workers=1) as executor:
            receiver = executor.submit(
                pyzarlib.receive_recoverable_stream,
                output, connect_receiver, max_reconnects=3, reconnect_delay_ms=0,
            )
            pyzarlib.send_recoverable_stream(
                io.BytesIO(payload), connect_sender, max_reconnects=3, reconnect_delay_ms=0
            )
            receiver.result(timeout=5)
        assert output.getvalue() == payload
        assert sender_connections == 2
        assert receiver_connections == (1 if fault == "connect" else 2)
        assert not output.closed
    finally:
        for sock in sockets:
            sock.close()


def test_recoverable_stream_errors_and_retry_limits():
    attempts = 0

    def offline():
        nonlocal attempts
        attempts += 1
        raise ConnectionRefusedError("offline")

    with pytest.raises(ConnectionRefusedError, match="offline"):
        pyzarlib.send_recoverable_stream(
            io.BytesIO(b"data"), offline, max_reconnects=2, reconnect_delay_ms=0
        )
    assert attempts == 3

    attempts = 0

    def disconnected():
        nonlocal attempts
        attempts += 1
        raise OSError(errno.ENOTCONN, "not connected")

    with pytest.raises(OSError, match="not connected"):
        pyzarlib.send_recoverable_stream(
            io.BytesIO(), disconnected, max_reconnects=1, reconnect_delay_ms=0
        )
    assert attempts == 2

    def bad_connector():
        raise MarkerError("connector failed")

    with pytest.raises(MarkerError, match="connector failed"):
        pyzarlib.receive_recoverable_stream(io.BytesIO(), bad_connector)

    class BadSource:
        def read(self, size):
            raise MarkerError("source failed")

    with pytest.raises(MarkerError, match="source failed"):
        pyzarlib.send_recoverable_stream(BadSource(), bad_connector)

    class BrokenTransport:
        def write(self, data):
            raise ConnectionResetError("write failed")

        def flush(self):
            pass

    with pytest.raises(ConnectionResetError, match="write failed"):
        pyzarlib.send_recoverable_stream(
            io.BytesIO(), BrokenTransport, max_reconnects=1, reconnect_delay_ms=0
        )

    class BadFlush:
        def write(self, data):
            return len(data)

        def flush(self):
            return 1

    with pytest.raises(TypeError, match="flush.*None"):
        pyzarlib.send_recoverable_stream(io.BytesIO(), BadFlush, max_reconnects=0)


@pytest.mark.parametrize(
    "error",
    [
        BrokenPipeError("broken pipe"),
        ConnectionAbortedError("aborted"),
        TimeoutError("timed out"),
        BlockingIOError("would block"),
        EOFError("unexpected eof"),
        OSError("without an errno"),
    ],
)
def test_recoverable_stream_preserves_connector_error_kinds(error):
    def connect():
        raise error

    with pytest.raises(type(error), match=str(error)):
        pyzarlib.send_recoverable_stream(
            io.BytesIO(), connect, max_reconnects=0, reconnect_delay_ms=0
        )


def test_recoverable_stream_propagates_destination_errors():
    left, right = socket.socketpair()
    left.settimeout(3)
    right.settimeout(3)

    class Transport:
        def __init__(self, sock):
            self.sock = sock

        def read(self, size):
            return self.sock.recv(size)

        def write(self, data):
            return self.sock.send(data)

        def flush(self):
            pass

    class BadDestination:
        def write(self, data):
            right.close()
            raise MarkerError("destination failed")

    try:
        with ThreadPoolExecutor(max_workers=1) as executor:
            sender = executor.submit(
                pyzarlib.send_recoverable_stream,
                io.BytesIO(b"payload"), lambda: Transport(left), max_reconnects=0,
            )
            with pytest.raises(MarkerError, match="destination failed"):
                pyzarlib.receive_recoverable_stream(
                    BadDestination(), lambda: Transport(right), max_reconnects=0
                )
            with pytest.raises((ConnectionError, RuntimeError)):
                sender.result(timeout=5)
    finally:
        left.close()
        right.close()


def test_compressed_stream_roundtrip_and_resume():
    transport = io.BytesIO()
    writer = pyzarlib.CompressedStream(transport)
    assert writer.next_write_block() is None
    assert writer.write(b"first") == 5
    writer.flush()
    first = writer.last_written_block()
    assert first is not None and len(first[0]) == 16 and first[1] == 0
    next_id = writer.next_write_block()
    assert next_id == (first[0], 1)
    assert writer.finish() is transport
    with pytest.raises(ValueError, match="finished"):
        writer.write(b"more")

    resumed = pyzarlib.CompressedStream(transport, next_write=next_id)
    assert resumed.write(b"second") == 6
    assert resumed.finish() is transport

    transport.seek(0)
    reader = pyzarlib.CompressedStream(transport)
    assert reader.read(2) == b"fi"
    assert reader.last_read_block() is None
    assert reader.read(100) == b"rst"
    assert reader.last_read_block() == first
    resumed_reader = pyzarlib.CompressedStream(transport, next_read=next_id)
    assert resumed_reader.read(100) == b"second"
    assert resumed_reader.last_read_block() == next_id
    assert resumed_reader.read(100) == b""


def test_compressed_stream_errors_legacy_and_flush():
    with pytest.raises(ValueError, match="16 bytes"):
        pyzarlib.CompressedStream(io.BytesIO(), next_write=(b"short", 0))
    with pytest.raises(ValueError, match="legacy"):
        pyzarlib.CompressedStream(io.BytesIO(), legacy=True, next_read=(bytes(16), 0))
    transport = io.BytesIO()
    writer = pyzarlib.CompressedStream(transport, legacy=True)
    writer.write(b"legacy")
    writer.finish()
    transport.seek(0)
    reader = pyzarlib.CompressedStream(transport, legacy=True)
    assert reader.read(10) == b"legacy"
    assert reader.last_read_block() is None

    class BrokenFlush(io.BytesIO):
        def flush(self):
            raise MarkerError("flush")

    broken = pyzarlib.CompressedStream(BrokenFlush())
    broken.write(b"data")
    with pytest.raises(MarkerError, match="flush"):
        broken.flush()
    with pytest.raises(RuntimeError, match="transport write failed"):
        broken.flush()

    damaged = pyzarlib.CompressedStream(io.BytesIO(b"invalid block"))
    with pytest.raises(RuntimeError):
        damaged.read(10)


def test_compressed_stream_all_operations_fail_after_finish():
    stream = pyzarlib.CompressedStream(io.BytesIO())
    stream.finish()

    for operation in (
        lambda: stream.read(1),
        lambda: stream.write(b"data"),
        stream.flush,
        stream.finish,
        stream.last_written_block,
        stream.last_read_block,
        stream.next_write_block,
    ):
        with pytest.raises(ValueError, match="finished"):
            operation()


def test_stream_entry_and_metadata_validation():
    def create(**kwargs):
        pyzarlib.create_archive_from_streams(io.BytesIO(), [], **kwargs)

    with pytest.raises(ValueError, match="path.*required"):
        create(entries=[{"type": "directory"}])
    with pytest.raises(ValueError, match="type.*required"):
        create(entries=[{"path": "entry"}])
    with pytest.raises(ValueError, match="unknown stream entry type"):
        create(entries=[{"path": "entry", "type": "unsupported"}])
    with pytest.raises(ValueError):
        create(entries=[{"path": "../invalid", "type": "directory"}])
    with pytest.raises(ValueError, match="major.*required"):
        create(entries=[{"path": "device", "type": "character_device"}])
    with pytest.raises(ValueError, match="minor.*required"):
        create(entries=[{"path": "device", "type": "block_device", "major": 1}])

    archive = io.BytesIO()

    def create_archive(**kwargs):
        pyzarlib.create_archive_from_streams(archive, [], **kwargs)

    create_archive(
        entries=[{"path": "directory", "type": "directory"}],
        entry_metadata=[{"path": "directory", "platform": "unix"}],
    )
    assert archive.getvalue()


def test_inspect_archive_stream_rejects_unknown_operation():
    with pytest.raises(ValueError, match="operation must be"):
        pyzarlib.inspect_archive_stream(io.BytesIO(), "unknown", limits={})


class BrokenStream(io.BytesIO):
    def __init__(self, method, value=None, raises=False):
        super().__init__()
        self.method = method
        self.value = value
        self.raises = raises

    def callback(self):
        if self.raises:
            raise MarkerError(self.method)
        return self.value

    def read(self, size=-1):
        return self.callback() if self.method == "read" else super().read(size)

    def write(self, data):
        return self.callback() if self.method == "write" else super().write(data)

    def seek(self, offset, whence=0):
        return self.callback() if self.method == "seek" else super().seek(offset, whence)


@pytest.mark.parametrize("method", ["read", "write", "seek"])
def test_stream_callback_exceptions_propagate(method):
    broken = BrokenStream(method, raises=True)
    with pytest.raises(MarkerError, match=method):
        if method == "read":
            pyzarlib.create_archive_from_streams(io.BytesIO(), [("f", broken)])
        else:
            pyzarlib.create_archive_from_streams(broken, [("f", io.BytesIO(b"x"))])

    archive = io.BytesIO()
    pyzarlib.create_archive_from_streams(archive, [("f", io.BytesIO(b"x"))])
    with pytest.raises(MarkerError, match=method):
        if method == "write":
            pyzarlib.extract_file_to_stream(archive, "f", broken)
        else:
            broken = BrokenStream(method, raises=True)
            broken.write(archive.getvalue())
            pyzarlib.extract_file_to_stream(broken, "f", io.BytesIO())


@pytest.mark.parametrize("value", [None, "text", b"x" * 65537])
def test_invalid_read_results(value):
    with pytest.raises((TypeError, ValueError)):
        pyzarlib.create_archive_from_streams(
            io.BytesIO(), [("f", BrokenStream("read", value))], block_size=65536
        )


@pytest.mark.parametrize("value", [None, 0, -1, True, 999999, "1"])
def test_invalid_write_results(value):
    with pytest.raises((TypeError, ValueError)):
        pyzarlib.create_archive_from_streams(BrokenStream("write", value), [])


@pytest.mark.parametrize("value", [None, -1, True, "0"])
def test_invalid_seek_results(value):
    with pytest.raises((TypeError, ValueError)):
        pyzarlib.create_archive_from_streams(BrokenStream("seek", value), [])


def test_invalid_options_and_partial_archive():
    for kwargs in ({"block_size": 0}, {"compression_level": 23}, {"aead": "invalid"},
                   {"encryption_scope": "invalid"}):
        with pytest.raises(ValueError):
            pyzarlib.create_archive_from_streams(io.BytesIO(), [], **kwargs)
    with pytest.raises(RuntimeError):
        pyzarlib.create_archive_from_streams(io.BytesIO(b"not empty"), [])
    archive = io.BytesIO()
    with pytest.raises(MarkerError):
        pyzarlib.create_archive_from_streams(archive, [("f", BrokenStream("read", raises=True))])
    assert archive.getvalue()

    class PartialOutput(io.BytesIO):
        def write(self, data):
            if self.tell():
                raise MarkerError("output")
            return super().write(data[:1])

    archive = io.BytesIO()
    pyzarlib.create_archive_from_streams(archive, [("f", io.BytesIO(b"content"))])
    output = PartialOutput()
    with pytest.raises(MarkerError, match="output"):
        pyzarlib.extract_file_to_stream(archive, "f", output)
    assert output.getvalue() == b"c"


def test_streams_are_not_flushed():
    class NoFlush(io.BytesIO):
        def flush(self):
            raise MarkerError("flush")

    archive = NoFlush()
    pyzarlib.create_archive_from_streams(archive, [("f", io.BytesIO(b"ok"))])
    output = NoFlush()
    pyzarlib.extract_file_to_stream(archive, "f", output)
    assert output.getvalue() == b"ok"


def test_independent_streams_are_thread_safe():
    def roundtrip(index):
        data = str(index).encode() * 10000
        archive = io.BytesIO()
        pyzarlib.create_archive_from_streams(archive, [("f", io.BytesIO(data))])
        output = io.BytesIO()
        pyzarlib.extract_file_to_stream(archive, "f", output)
        return output.getvalue() == data

    with ThreadPoolExecutor(max_workers=4) as executor:
        assert all(executor.map(roundtrip, range(8)))
