"""Bounded local snapshots and recoverable archive transfers."""

from __future__ import annotations

import fnmatch
import io
import os
import posixpath
import stat
import tempfile
from pathlib import Path, PurePosixPath
from typing import Any, Optional

from . import protocol
from .client import Client, Config, archive_passwords, read_password_file, transfer_id

MAX_TRANSFER_BYTES = 32 * 1024 * 1024
MAX_UPLOAD_ENTRIES = 8192
MAX_PATTERNS = 64

ARCHIVE_LIMITS = {
    "max_archive_bytes": MAX_TRANSFER_BYTES,
    "max_commits": 512,
    "max_total_header_size": 16 * 1024 * 1024,
    "max_frame_payload_size": 64 * 1024 * 1024,
    "max_uncompressed_block_size": 32 * 1024 * 1024,
    "max_blocks": 1_000_000,
    "max_logical_header_size": 64 * 1024 * 1024,
    "max_memory_kib": 131072,
    "max_iterations": 4,
    "max_parallelism": 4,
    "max_total_kib_iterations": 65536 * 3 * 8,
}


class SocketStream:
    def __init__(self, client: Client):
        self.client = client

    def read(self, size: int) -> bytes:
        return self.client.socket.recv(size)

    def write(self, data: bytes) -> int:
        self.client.socket.sendall(data)
        return len(data)

    def flush(self) -> None:
        return None


class LimitedWriter:
    def __init__(self, output: Any, limit: int):
        self.output = output
        self.remaining = limit

    def write(self, data: bytes) -> int:
        if len(data) > self.remaining:
            raise OSError("download size limit exceeded")
        written = self.output.write(data)
        if not isinstance(written, int) or written <= 0 or written > len(data):
            raise OSError("download destination stopped accepting data")
        self.remaining -= written
        return written

    def flush(self) -> None:
        self.output.flush()


def _selected(path: str, patterns: list[str]) -> bool:
    if not patterns:
        return True
    return any(fnmatch.fnmatchcase(path, pattern) for pattern in patterns)


def _metadata(path: str, value: os.stat_result) -> dict[str, Any]:
    is_windows = os.name == "nt"
    permissions = (
        int(not bool(value.st_mode & stat.S_IWRITE))
        if is_windows
        else int(value.st_mode & 0o7777)
    )
    result: dict[str, Any] = {
        "path": path,
        "platform": "windows" if is_windows else "unix",
        "permissions": permissions,
        "modified_unix_millis": _unix_millis(value.st_mtime_ns),
        "accessed_unix_millis": _unix_millis(value.st_atime_ns),
    }
    created_ns = getattr(value, "st_birthtime_ns", None)
    if created_ns is not None:
        result["created_unix_millis"] = _unix_millis(created_ns)
    elif is_windows:
        result["created_unix_millis"] = _unix_millis(value.st_ctime_ns)
    if not is_windows:
        result["owner"] = value.st_uid
        result["group"] = value.st_gid
    return result


def _unix_millis(nanoseconds: int) -> int:
    if nanoseconds < 0:
        return -((-nanoseconds) // 1_000_000)
    return nanoseconds // 1_000_000


def _fingerprint(value: os.stat_result) -> tuple[int, ...]:
    return (
        value.st_dev,
        value.st_ino,
        value.st_mode,
        value.st_size,
        value.st_mtime_ns,
        value.st_ctime_ns,
    )


def _read_file(
    path: Path,
    expected: os.stat_result,
    remaining: int,
    *,
    parent_fd: Optional[int] = None,
    name: Optional[str] = None,
) -> bytes:
    flags = os.O_RDONLY
    if hasattr(os, "O_NOFOLLOW"):
        flags |= os.O_NOFOLLOW
    if hasattr(os, "O_NONBLOCK"):
        flags |= os.O_NONBLOCK
    if parent_fd is not None and name is not None:
        descriptor = os.open(name, flags, dir_fd=parent_fd)
    else:
        descriptor = os.open(path, flags)
    try:
        before = os.fstat(descriptor)
        if not stat.S_ISREG(before.st_mode) or _fingerprint(before) != _fingerprint(expected):
            raise RuntimeError("upload source changed during snapshot")
        chunks = bytearray()
        while len(chunks) <= remaining:
            part = os.read(descriptor, min(1024 * 1024, remaining + 1 - len(chunks)))
            if not part:
                break
            chunks.extend(part)
        after = os.fstat(descriptor)
        path_after = (
            os.stat(name, dir_fd=parent_fd, follow_symlinks=False)
            if parent_fd is not None and name is not None
            else path.lstat()
        )
        if (
            _fingerprint(before) != _fingerprint(after)
            or _fingerprint(after) != _fingerprint(path_after)
            or len(chunks) != after.st_size
        ):
            raise RuntimeError("upload source changed during snapshot")
        if len(chunks) > remaining:
            raise ValueError("upload size limit exceeded")
        return bytes(chunks)
    finally:
        os.close(descriptor)


def _snapshot(source: Path, patterns: list[str], include_metadata: bool) -> tuple[Any, ...]:
    if len(patterns) > MAX_PATTERNS:
        raise ValueError("too many upload patterns")
    root_info = source.lstat()
    if stat.S_ISLNK(root_info.st_mode):
        raise ValueError("upload source must not be a symbolic link")

    files: list[tuple[str, bytes, Optional[dict[str, Any]]]] = []
    directories: list[tuple[str, Optional[dict[str, Any]]]] = []
    special: list[tuple[str, dict[str, Any], Optional[dict[str, Any]]]] = []
    total = 0
    count = 0

    directory_flags = os.O_RDONLY | getattr(os, "O_DIRECTORY", 0) | getattr(os, "O_NOFOLLOW", 0)
    use_directory_descriptors = os.name != "nt"

    def visit(directory: Path, prefix: str, directory_fd: Optional[int] = None) -> None:
        nonlocal total, count
        directory_before = os.fstat(directory_fd) if directory_fd is not None else directory.lstat()
        iterator = os.scandir(directory_fd) if directory_fd is not None else os.scandir(directory)
        with iterator as entries:
            for entry in entries:
                count += 1
                if count > MAX_UPLOAD_ENTRIES:
                    raise ValueError("upload entry limit exceeded")
                name = entry.name
                if not isinstance(name, str) or name in (".", "..") or "/" in name:
                    raise ValueError("upload contains an invalid path")
                try:
                    name.encode("utf-8")
                except UnicodeEncodeError as error:
                    raise ValueError("upload contains a non-UTF-8 path") from error
                relative = f"{prefix}/{name}" if prefix else name
                if "\\" in relative or relative.startswith("/"):
                    raise ValueError("upload contains an invalid path")
                path = directory / name
                value = (
                    os.stat(name, dir_fd=directory_fd, follow_symlinks=False)
                    if directory_fd is not None
                    else path.lstat()
                )
                if stat.S_ISDIR(value.st_mode):
                    child_fd: Optional[int] = None
                    if directory_fd is not None:
                        child_fd = os.open(name, directory_flags, dir_fd=directory_fd)
                        child_info = os.fstat(child_fd)
                        if _fingerprint(value) != _fingerprint(child_info):
                            os.close(child_fd)
                            raise RuntimeError("upload source changed during snapshot")
                        value = child_info
                    directories.append(
                        (relative, _metadata(relative, value) if include_metadata else None)
                    )
                    try:
                        visit(path, relative, child_fd)
                        after = os.fstat(child_fd) if child_fd is not None else path.lstat()
                        if _fingerprint(value) != _fingerprint(after):
                            raise RuntimeError("upload source changed during snapshot")
                    finally:
                        if child_fd is not None:
                            os.close(child_fd)
                    continue
                if not _selected(relative, patterns):
                    continue
                if stat.S_ISREG(value.st_mode):
                    data = _read_file(
                        path,
                        value,
                        MAX_TRANSFER_BYTES - total,
                        parent_fd=directory_fd,
                        name=name if directory_fd is not None else None,
                    )
                    total += len(data)
                    current = (
                        os.stat(name, dir_fd=directory_fd, follow_symlinks=False)
                        if directory_fd is not None
                        else path.lstat()
                    )
                    files.append(
                        (relative, data, _metadata(relative, current) if include_metadata else None)
                    )
                elif stat.S_ISLNK(value.st_mode):
                    target = (
                        os.readlink(name, dir_fd=directory_fd)
                        if directory_fd is not None
                        else os.readlink(path)
                    )
                    if os.name == "nt":
                        target = target.replace("\\", "/")
                    if len(target.encode("utf-8")) > 4096:
                        raise ValueError("upload link target is too long")
                    after = (
                        os.stat(name, dir_fd=directory_fd, follow_symlinks=False)
                        if directory_fd is not None
                        else path.lstat()
                    )
                    if _fingerprint(value) != _fingerprint(after):
                        raise RuntimeError("upload source changed during snapshot")
                    special.append(
                        (
                            relative,
                            {"path": relative, "type": "symlink", "target": target},
                            _metadata(relative, after) if include_metadata else None,
                        )
                    )
                elif os.name != "nt" and stat.S_ISFIFO(value.st_mode):
                    special.append(
                        (
                            relative,
                            {"path": relative, "type": "named_pipe"},
                            _metadata(relative, value) if include_metadata else None,
                        )
                    )
                elif os.name != "nt" and stat.S_ISSOCK(value.st_mode):
                    special.append(
                        (
                            relative,
                            {"path": relative, "type": "unix_socket"},
                            _metadata(relative, value) if include_metadata else None,
                        )
                    )
                elif os.name != "nt" and (stat.S_ISCHR(value.st_mode) or stat.S_ISBLK(value.st_mode)):
                    major, minor = os.major(value.st_rdev), os.minor(value.st_rdev)
                    special.append(
                        (
                            relative,
                            {
                                "path": relative,
                                "type": "character_device" if stat.S_ISCHR(value.st_mode) else "block_device",
                                "major": major,
                                "minor": minor,
                            },
                            _metadata(relative, value) if include_metadata else None,
                        )
                    )
                else:
                    raise ValueError(f"upload contains unsupported entry: {relative}")
        directory_after = os.fstat(directory_fd) if directory_fd is not None else directory.lstat()
        if _fingerprint(directory_before) != _fingerprint(directory_after):
            raise RuntimeError("upload source changed during snapshot")

    if stat.S_ISDIR(root_info.st_mode):
        root_fd: Optional[int] = None
        if use_directory_descriptors:
            root_fd = os.open(source, directory_flags)
            if _fingerprint(root_info) != _fingerprint(os.fstat(root_fd)):
                os.close(root_fd)
                raise RuntimeError("upload source changed during snapshot")
        try:
            visit(source, "", root_fd)
        finally:
            if root_fd is not None:
                os.close(root_fd)
    elif stat.S_ISREG(root_info.st_mode):
        if patterns:
            raise ValueError("patterns cannot be used with a single-file upload")
        relative = source.name
        try:
            relative.encode("utf-8")
        except UnicodeEncodeError as error:
            raise ValueError("upload contains a non-UTF-8 path") from error
        data = _read_file(source, root_info, MAX_TRANSFER_BYTES)
        files.append(
            (relative, data, _metadata(relative, source.lstat()) if include_metadata else None)
        )
    else:
        raise ValueError("upload source must be a regular file or directory")

    files.sort(key=lambda item: item[0])
    directories.sort(key=lambda item: item[0])
    special.sort(key=lambda item: item[0])
    needed_directories = {
        path
        for path, _ in directories
        if _selected(path, patterns)
        or any(item[0].startswith(path + "/") for item in files)
        or any(item[0].startswith(path + "/") for item in special)
    }
    changes = [item[1] for item in special]
    changes.extend({"path": path, "type": "directory"} for path in sorted(needed_directories))
    metadata = [
        item[2]
        for item in files
        if item[2] is not None
    ]
    metadata.extend(
        entry_meta
        for path, entry_meta in directories
        if path in needed_directories and entry_meta is not None
    )
    metadata.extend(item[2] for item in special if item[2] is not None)
    return (
        [(path, data) for path, data, _ in files],
        changes,
        metadata,
        total,
    )


def build_upload_archive(source: Path, patterns: list[str], include_metadata: bool) -> bytes:
    import pyzarlib

    first = _snapshot(source, patterns, include_metadata)
    second = _snapshot(source, patterns, include_metadata)

    def without_access_time(snapshot: tuple[Any, ...]) -> tuple[Any, ...]:
        files, entries, metadata, total = snapshot
        clean_metadata = [
            {key: value for key, value in item.items() if key != "accessed_unix_millis"}
            for item in metadata
        ]
        clean_files = [(path, data) for path, data in files]
        clean_entries = [
            {key: value for key, value in item.items() if key != "accessed_unix_millis"}
            for item in entries
        ]
        return clean_files, clean_entries, clean_metadata, total

    if without_access_time(first) != without_access_time(second):
        raise RuntimeError("upload source changed during snapshot")
    inputs, entries, metadata, total = first
    if total > MAX_TRANSFER_BYTES:
        raise ValueError("upload size limit exceeded")
    archive = io.BytesIO()
    pyzarlib.create_archive_from_streams(
        archive,
        [(path, io.BytesIO(data)) for path, data in inputs],
        entries=entries,
        entry_metadata=metadata,
    )
    payload = archive.getvalue()
    if len(payload) > MAX_TRANSFER_BYTES:
        raise ValueError("upload size limit exceeded")
    return payload


def upload_archive(
    client: Client,
    config: Config,
    namespace: str,
    archive: Optional[str],
    operation_id: str,
    payload: bytes,
    *,
    include_metadata: bool,
    append: bool,
    commit_name: Optional[str],
    commit_description: Optional[str],
    new_password_file: Optional[Path],
    archive_password_file: Optional[Path],
    password_for: list[str],
) -> Any:
    manifest, passwords = archive_passwords(archive_password_file, password_for)
    new_password = None
    clients = [client]
    try:
        if new_password_file is not None:
            new_password = read_password_file(new_password_file)
        parameters: dict[str, Any] = {
            "namespace": namespace,
            "archive": archive,
            "operation_id": operation_id,
            "include_metadata": include_metadata,
        }
        if append:
            parameters["append"] = True
        if commit_name is not None:
            parameters["commit_name"] = commit_name
        if commit_description is not None:
            parameters["commit_description"] = commit_description
        if new_password is not None:
            parameters["encrypt"] = True
        if append and new_password is not None:
            parameters["passwords"] = manifest
        client._send_request("upload-archive", parameters, 2)
        ready = client._response(2)
        if append and new_password is not None:
            if ready != {"send_passwords": True}:
                raise ValueError("invalid password exchange response")
            default, overrides = passwords
            if default is not None:
                protocol.write_secret(client.stream, default)
            for _, value in overrides:
                protocol.write_secret(client.stream, value)
            protocol.write_secret(client.stream, new_password)
            ready = client._response(2)
        elif new_password is not None:
            if ready != {"send_new_password": True}:
                raise ValueError("invalid new-password response")
            protocol.write_secret(client.stream, new_password)
            ready = client._response(2)
        identifier = transfer_id(ready)
        first = True

        def connector() -> SocketStream:
            nonlocal first
            if first:
                first = False
                return SocketStream(client)
            resumed = client.reconnect("upload-resume-v1", "upload", identifier)
            clients.append(resumed)
            return SocketStream(resumed)

        import pyzarlib

        pyzarlib.send_recoverable_stream(
            io.BytesIO(payload),
            connector,
            max_reconnects=config.retry_count,
            reconnect_delay_ms=config.retry_delay_ms,
        )
        result = clients[-1]._response(2)
        if (
            not isinstance(result, dict)
            or result.get("operation_id") != operation_id
            or result.get("status") != "committed"
        ):
            raise RuntimeError("upload completion uncertain; query operation status before retrying")
        return result
    finally:
        for resumed in clients[1:]:
            resumed.close()
        if new_password is not None:
            new_password.clear()
        if passwords[0] is not None:
            passwords[0].clear()
        for _, value in passwords[1]:
            value.clear()


def _safe_destination(root: Path) -> Path:
    if ".." in root.parts:
        raise ValueError("directory destination contains a parent path component")
    root = root.absolute()
    current = Path(root.anchor)
    for component in root.parts[1:]:
        current = current / component
        try:
            value = current.lstat()
        except FileNotFoundError as error:
            raise ValueError("directory destination must already exist") from error
        if stat.S_ISLNK(value.st_mode) or not stat.S_ISDIR(value.st_mode):
            raise ValueError("directory destination contains a symlink or non-directory")
    return root


def _publish_directory(staging: Path, destination: Path, overwrite: bool) -> None:
    root = _safe_destination(destination)
    directories: list[Path] = []
    files: list[Path] = []
    for current, child_dirs, file_names in os.walk(staging, topdown=True, followlinks=False):
        current_path = Path(current)
        child_dirs.sort()
        for name in child_dirs:
            source = current_path / name
            if stat.S_ISLNK(source.lstat().st_mode):
                files.append(source)
            else:
                directories.append(source)
        files.extend(current_path / name for name in sorted(file_names))
    directories.sort(key=lambda item: (len(item.relative_to(staging).parts), item.as_posix()))
    files.sort(key=lambda item: item.relative_to(staging).as_posix())
    directory_names = {
        _validate_archive_path(item.relative_to(staging).as_posix())
        for item in directories
    }
    regular_file_names = {
        _validate_archive_path(item.relative_to(staging).as_posix())
        for item in files
        if not item.is_symlink()
    }
    for source in files:
        if not source.is_symlink():
            continue
        relative = _validate_archive_path(source.relative_to(staging).as_posix())
        resolved = _resolve_link_target(relative, os.readlink(source))
        if resolved not in regular_file_names and resolved not in directory_names:
            raise ValueError(f"symbolic link target is not a selected entry: {relative}")
        source.unlink()
        source.symlink_to(posixpath.relpath(resolved, posixpath.dirname(relative) or "."))

    for source in directories:
        target = root / source.relative_to(staging)
        _validate_existing_parent(root, target.parent)
        try:
            info = target.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(info.st_mode) or not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"unsafe or conflicting destination: {target}")
    for source in files:
        relative = source.relative_to(staging)
        target = root / relative
        _validate_existing_parent(root, target.parent)
        try:
            info = target.lstat()
        except FileNotFoundError:
            info = None
        if info is not None:
            if stat.S_ISLNK(info.st_mode) or not overwrite:
                raise FileExistsError(f"destination exists: {target}")
            if not stat.S_ISREG(info.st_mode):
                raise ValueError(f"unsafe destination: {target}")
        if source.is_symlink():
            _validate_link_target(relative.as_posix(), os.readlink(source))

    for source in directories:
        target = root / source.relative_to(staging)
        _ensure_target_parent(root, target.parent)
        target.mkdir(exist_ok=True)
    for source in (item for item in files if not item.is_symlink()):
        target = root / source.relative_to(staging)
        _ensure_target_parent(root, target.parent)
        os.replace(source, target)
    for source in (item for item in files if item.is_symlink()):
        target = root / source.relative_to(staging)
        _ensure_target_parent(root, target.parent)
        os.replace(source, target)


def _ensure_target_parent(root: Path, parent: Path) -> None:
    relative = parent.relative_to(root)
    current = root
    for component in relative.parts:
        current = current / component
        info = current.lstat()
        if stat.S_ISLNK(info.st_mode) or not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"unsafe destination path: {current}")


def _validate_existing_parent(root: Path, parent: Path) -> None:
    relative = parent.relative_to(root)
    current = root
    for component in relative.parts:
        current = current / component
        try:
            info = current.lstat()
        except FileNotFoundError:
            return
        if stat.S_ISLNK(info.st_mode) or not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"unsafe destination path: {current}")


def _validate_link_target(path: str, target: str) -> None:
    _resolve_link_target(path, target)


def _validate_archive_path(path: str) -> str:
    components = path.split("/")
    if not path or any(
        component in ("", ".", "..") or any(char in component for char in "\\:\0")
        for component in components
    ):
        raise ValueError("unsafe archive path")
    return path


def _resolve_link_target(path: str, target: str) -> str:
    _validate_archive_path(path)
    if (
        not target
        or target.startswith("/")
        or any(char in target for char in "\\:\0")
    ):
        raise ValueError("unsafe symbolic link target")
    stack = list(PurePosixPath(path).parent.parts)
    for component in target.split("/"):
        if component in ("", "."):
            continue
        if component == "..":
            if not stack:
                raise ValueError("symbolic link escapes the destination")
            stack.pop()
        else:
            stack.append(component)
    if not stack:
        raise ValueError("symbolic link target must be a selected entry")
    return "/".join(stack)


def _snapshot_local_archive(path: Path) -> bytes:
    initial = path.lstat()
    if stat.S_ISLNK(initial.st_mode) or not stat.S_ISREG(initial.st_mode):
        raise ValueError("local archive destination must be a regular file")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    descriptor = os.open(path, flags)
    try:
        before = os.fstat(descriptor)
        if not stat.S_ISREG(before.st_mode) or before.st_size > MAX_TRANSFER_BYTES:
            raise ValueError("invalid local archive or size")
        chunks = bytearray()
        while len(chunks) <= MAX_TRANSFER_BYTES:
            part = os.read(
                descriptor,
                min(1024 * 1024, MAX_TRANSFER_BYTES + 1 - len(chunks)),
            )
            if not part:
                break
            chunks.extend(part)
        after = os.fstat(descriptor)
        path_after = path.lstat()
        if (
            _fingerprint(before) != _fingerprint(after)
            or _fingerprint(after) != _fingerprint(path_after)
            or len(chunks) != after.st_size
            or len(chunks) > MAX_TRANSFER_BYTES
        ):
            raise RuntimeError("local archive changed during snapshot")
        return bytes(chunks)
    finally:
        os.close(descriptor)


def _download_archive_bytes(
    archive_path: Path,
    destination: Path,
    *,
    append: bool,
    commit_name: Optional[str],
    commit_description: Optional[str],
    new_password_file: Optional[Path],
    local_archive_password_file: Optional[Path],
    local_password_for: list[str],
    expected_original: Optional[bytes] = None,
    expected_destination_exists: Optional[bool] = None,
) -> None:
    import pyzarlib

    new_password = None
    local_manifest, local_passwords = archive_passwords(
        local_archive_password_file, local_password_for
    )
    try:
        if new_password_file is not None:
            new_password = read_password_file(new_password_file)
        destination_exists = destination.exists() or destination.is_symlink()
        if (
            expected_destination_exists is not None
            and destination_exists != expected_destination_exists
        ):
            raise RuntimeError("local archive destination changed during download")
        if destination_exists and not append:
            raise FileExistsError("local archive exists; specify --append")
        if append and not destination_exists:
            raise FileNotFoundError("local archive does not exist; cannot append")
        payload = archive_path.read_bytes()
        ids = pyzarlib.list_commit_ids_bytes(payload, limits=ARCHIVE_LIMITS)
        if len(ids) != 1:
            raise ValueError("downloaded archive must contain exactly one commit")
        if not destination_exists and new_password is not None:
            payload = pyzarlib.change_archive_encryption_bytes(
                payload,
                ids[0],
                ids[0],
                "encrypt",
                limits=ARCHIVE_LIMITS,
                new_password=new_password,
            )
            ids = pyzarlib.list_commit_ids_bytes(payload, limits=ARCHIVE_LIMITS)
            if len(ids) != 1:
                raise ValueError("encrypted download must contain exactly one commit")
        if commit_name is not None or commit_description is not None:
            payload = pyzarlib.update_commit_details_bytes(
                payload,
                ids[0],
                limits=ARCHIVE_LIMITS,
                name=commit_name,
                description=commit_description,
                password=new_password
                if not destination_exists
                else None,
            )
        if len(payload) > MAX_TRANSFER_BYTES:
            raise ValueError("local archive size limit exceeded")
        if destination_exists:
            original = (
                expected_original
                if expected_destination_exists is True
                else _snapshot_local_archive(destination)
            )
            if original is None:
                raise RuntimeError("missing local archive snapshot")
            if expected_destination_exists is True and _snapshot_local_archive(destination) != original:
                raise RuntimeError("local archive changed during download")
            passwords = {commit_id: value for commit_id, value in local_passwords[1]}
            if local_manifest is not None and new_password is None:
                raise ValueError("local archive passwords require a new commit password")
            result = pyzarlib.append_archive_bytes(
                original,
                payload,
                limits=ARCHIVE_LIMITS,
                password=local_passwords[0],
                passwords=passwords or None,
                new_password=new_password,
            )
            if len(result) > MAX_TRANSFER_BYTES:
                raise ValueError("local archive size limit exceeded")
            temporary = tempfile.NamedTemporaryFile(
                mode="wb",
                prefix=f".{destination.name}.",
                suffix=".tmp",
                dir=destination.parent or Path("."),
                delete=False,
            )
            temporary_path = Path(temporary.name)
            try:
                with temporary:
                    temporary.write(result)
                    temporary.flush()
                    os.fsync(temporary.fileno())
                if _snapshot_local_archive(destination) != original:
                    raise RuntimeError("local archive changed before publication")
                os.replace(temporary_path, destination)
            finally:
                try:
                    temporary_path.unlink()
                except FileNotFoundError:
                    pass
        else:
            if local_manifest is not None:
                raise ValueError("local archive passwords require an existing destination")
            temporary = tempfile.NamedTemporaryFile(
                mode="wb", prefix=f".{destination.name}.", suffix=".tmp",
                dir=destination.parent or Path("."),
                delete=False,
            )
            temporary_path = Path(temporary.name)
            try:
                with temporary:
                    temporary.write(payload)
                    temporary.flush()
                    os.fsync(temporary.fileno())
                os.link(temporary_path, destination)
            finally:
                temporary_path.unlink(missing_ok=True)
    finally:
        if new_password is not None:
            new_password.clear()
        if local_passwords[0] is not None:
            local_passwords[0].clear()
        for _, value in local_passwords[1]:
            value.clear()


def download_archive(
    client: Client,
    config: Config,
    parameters: dict[str, Any],
    archive_passwords_value: tuple[Optional[bytearray], list[tuple[str, bytearray]]],
    destination: Path,
    *,
    directory: bool,
    overwrite: bool,
    append: bool,
    commit_name: Optional[str],
    commit_description: Optional[str],
    new_password_file: Optional[Path],
    local_archive_password_file: Optional[Path],
    local_password_for: list[str],
) -> None:
    import pyzarlib

    request_parameters = dict(parameters)
    request_parameters["directory"] = directory
    if directory:
        request_parameters.pop("include_metadata", None)
    payload_passwords = archive_passwords_value
    expected_local_archive: Optional[bytes] = None
    expected_local_exists: Optional[bool] = None
    if not directory:
        expected_local_exists = destination.exists() or destination.is_symlink()
        if append and not expected_local_exists:
            raise FileNotFoundError("local archive does not exist; cannot append")
        if expected_local_exists and not append:
            raise FileExistsError("local archive exists; specify --append")
        if expected_local_exists:
            expected_local_archive = _snapshot_local_archive(destination)
        elif not (destination.parent or Path(".")).is_dir():
            raise ValueError("archive destination parent must already exist")
        if new_password_file is not None:
            password_check = read_password_file(new_password_file)
            password_check.clear()
    else:
        _safe_destination(destination)
    request_parameters["passwords"] = (
        {
            "default": payload_passwords[0] is not None,
            "commits": [item[0] for item in payload_passwords[1]],
        }
        if payload_passwords[0] is not None or payload_passwords[1]
        else None
    )
    client._send_request("download", request_parameters, 2)
    result = client._response(2)
    if payload_passwords[0] is not None or payload_passwords[1]:
        if result != {"send_passwords": True}:
            raise ValueError("invalid password exchange response")
        if payload_passwords[0] is not None:
            protocol.write_secret(client.stream, payload_passwords[0])
        for _, value in payload_passwords[1]:
            protocol.write_secret(client.stream, value)
        result = client._response(2)
    identifier = transfer_id(result)
    clients = [client]
    first = True

    def connector() -> SocketStream:
        nonlocal first
        if first:
            first = False
            return SocketStream(client)
        resumed = client.reconnect("download-resume-v1", "download", identifier)
        clients.append(resumed)
        return SocketStream(resumed)

    try:
        with tempfile.TemporaryDirectory(prefix="pyzarclient-") as directory_name:
            archive_path = Path(directory_name) / "download.zar"
            with archive_path.open("w+b") as output:
                pyzarlib.receive_recoverable_stream(
                    LimitedWriter(output, MAX_TRANSFER_BYTES),
                    connector,
                    max_reconnects=config.retry_count,
                    reconnect_delay_ms=config.retry_delay_ms,
                )
                response = clients[-1]._response(2)
                if response != {"complete": True}:
                    raise RuntimeError("invalid download completion")
            if archive_path.stat().st_size > MAX_TRANSFER_BYTES:
                raise ValueError("download size limit exceeded")
            # Validate the archive before creating or replacing any destination.
            history_passwords = {
                commit_id: password for commit_id, password in payload_passwords[1]
            }
            pyzarlib.list_archive(
                archive_path,
                password=payload_passwords[0],
                passwords=history_passwords or None,
            )
            if directory:
                if not destination.is_dir():
                    raise ValueError("directory destination must already exist")
                staging = Path(directory_name) / "extract"
                staging.mkdir()
                pyzarlib.extract_archive(
                    archive_path,
                    staging,
                    existing="error",
                    restore_symlinks=True,
                    password=payload_passwords[0],
                    passwords=history_passwords or None,
                )
                _publish_directory(staging, destination, overwrite)
            else:
                _download_archive_bytes(
                    archive_path,
                    destination,
                    append=append,
                    commit_name=commit_name,
                    commit_description=commit_description,
                    new_password_file=new_password_file,
                    local_archive_password_file=local_archive_password_file,
                    local_password_for=local_password_for,
                    expected_original=expected_local_archive,
                    expected_destination_exists=expected_local_exists,
                )
    finally:
        for resumed in clients[1:]:
            resumed.close()
        if payload_passwords[0] is not None:
            payload_passwords[0].clear()
        for _, value in payload_passwords[1]:
            value.clear()

