# pyzarlib API reference

This reference documents the Python names, call signatures, and result shapes
exported by `pyzarlib`. For setup, format compatibility, limits, security notes,
and extended examples, see the [package README](./README.md). The
[bindings overview](../../doc/bindings.md) describes runtime and portability
constraints shared by the language bindings.

## Conventions

- Archive and filesystem paths accept `str` or `pathlib.Path` where the
  signature uses a path argument. Archive-internal paths are strings using
  `/` separators.
- Passwords are `bytes` or `None`. `password` is a default password;
  `passwords` maps eight-hex-digit commit IDs to per-commit password bytes.
  An explicit commit password takes precedence over the default.
- `input_passwords` is separate from ZAR history passwords. It maps exact input
  path strings to passwords for encrypted ZIP and 7z files used as create/add
  inputs. SevenZip passwords must be valid UTF-8.
- Operations raise `ValueError` for invalid Python arguments and `RuntimeError`
  for archive or operation failures. Stream callback exceptions are propagated.
- Long-running Rust archive operations release the Python GIL. Where accepted,
  `on_progress(kind, message, value)` and `is_cancelled()` may be called from
  worker threads; make callbacks thread-safe. Cancellation is cooperative and
  failed operations can leave partial filesystem output.
- `include_files`, `exclude_files`, `include_folders`, and `exclude_folders`
  are sequences of fnmatch patterns. Filter details are in the
  [README](./README.md).

## Archive creation, update, and export

### `create_archive`

```python
create_archive(
    archive, paths, *, strict=False, overwrite=False,
    save_metadata=False, save_modification_time=False,
    save_creation_time=False, save_access_time=False, save_user=False,
    include_special_files=False, verbose=False,
    block_size=8388608, compression_level=3, password=None,
    include_files=None, exclude_files=None,
    include_folders=None, exclude_folders=None,
    aead="aes-256-gcm", encryption_scope="header-and-data",
    commit_name=None, commit_description=None, input_passwords=None,
    on_progress=None, is_cancelled=None,
) -> dict
```

Creates a single-commit archive. The returned dictionary contains the resolved
`block_size`, a `warnings` list, and the selected `aead` name. `overwrite=True`
allows replacing an existing destination. `input_passwords` is keyed by the
exact source paths in `paths`.

### `add_archive` and `add_overlay`

```python
add_archive(
    archive, paths, *, strict=False, save_metadata=False,
    save_modification_time=False, save_creation_time=False,
    save_access_time=False, save_user=False, include_special_files=False,
    verbose=False, block_size=8388608, compression_level=3,
    include_files=None, exclude_files=None,
    include_folders=None, exclude_folders=None, password=None,
    aead="aes-256-gcm", encryption_scope="header-and-data",
    passwords=None, input_passwords=None, commit_name=None,
    commit_description=None, base=None, folder=None,
    on_progress=None, is_cancelled=None,
) -> dict

add_overlay(base, overlay, paths, **options) -> dict
```

Appends a commit and returns `{"warnings": [...]}`. The `password` argument
both unlocks history and encrypts the new commit; `passwords` supplies
per-commit history passwords. Use `input_passwords` for encrypted external
ZIP/7z/RAR sources. If `base` is supplied, `archive` names the overlay and `folder`
may prefix new archive-relative paths. `add_overlay` is a convenience wrapper
that calls `add_archive` with `overlay` as the archive and `base` set.

### `export_archive`

```python
export_archive(
    archive, output, *, to=None, compression_level=6,
    compression_method=None, seven_zip_filter=None,
    output_password=None, passwords=None, overwrite=False,
    on_progress=None, is_cancelled=None,
) -> None
```

Exports the state through `to` (latest by default) to ZIP, 7z, RAR5, or TAR as
selected by the output suffix. `output_password` encrypts ZIP/7z output or RAR
data and headers; `password` is not an argument here because archive history
credentials are provided via `passwords`. ZIP, 7z, and RAR support output
passwords; TAR does not. `compression_method` accepts `deflate`, `deflate64`,
`bzip2`, `zstandard`, `xz`, `ppmd`, `lzma`, `lzma2`, `rar`, `brotli`, `lz4`,
`copy`, or `gzip`. Method and
format combinations and output suffixes are validated. 7z-only
`seven_zip_filter` accepts `bcj-x86`, `bcj-ppc`, `bcj-ia64`, `bcj-arm`,
`bcj-arm64`, `bcj-arm-thumb`, `bcj-sparc`, `bcj-risc-v`, `bcj2`, or `delta`.
Compression levels range from 0 through 9. Export is enabled by the
`archive-export` feature (enabled by default in this package).

## Commit and metadata operations

```python
remove_archive(archive, paths, *, password=None, passwords=None,
               aead="aes-256-gcm", encryption_scope="header-and-data",
               on_progress=None, is_cancelled=None) -> None

rename_archive_entries(archive, renames, *, base=None, password=None,
                       passwords=None, aead="aes-256-gcm",
                       encryption_scope="header-and-data") -> None

undo_archive(archive, commits=1) -> None

remove_archive_commits(archive, commits, *, output=None,
                       password=None, passwords=None) -> bool

join_archive(archive, from_id, to_id, *, block_size=8388608,
             compression_level=3, password=None, passwords=None,
             new_password=None, aead="aes-256-gcm",
             encryption_scope="header-and-data",
             on_progress=None, is_cancelled=None) -> dict

encrypt_archive_commits(archive, from_id, to_id, new_password, *,
                        output=None, aead="aes-256-gcm",
                        encryption_scope="header-and-data",
                        password=None, passwords=None, strict=False) -> None

change_encryption_for_commits(archive, from_id, to_id, new_password, *,
                              output=None, aead="aes-256-gcm",
                              encryption_scope="header-and-data",
                              password=None, passwords=None, strict=False) -> None

decrypt_archive_commits(archive, from_id, to_id, *, output=None,
                        password=None, passwords=None, strict=False) -> None

update_commit_details(archive, commit, *, name=None, description=None,
                      remove_name=False, remove_description=False,
                      password=None, passwords=None) -> None
```

`remove_archive` appends tombstones for archive-relative paths. `renames` is a
non-empty sequence of `(from, to)` canonical archive path pairs; `base` selects
overlay-aware rename. `undo_archive` removes trailing commits but preserves the
root commit. `remove_archive_commits` returns whether all retained headers were
replay-validated; the input is replaced unless `output` is given. `join_archive`
returns a warnings dictionary and joins an inclusive range. Encryption
transforms also use inclusive ranges in physical commit order; the distinction
between `encrypt_archive_commits` and
`change_encryption_for_commits` is that the latter only rewrites encrypted
commits. When `strict=False`, encrypted commits without supplied current
passwords may be left unchanged. `update_commit_details` sets fields with a
value, leaves a field unchanged when omitted, and removes it using the
corresponding `remove_*` boolean.

```python
check_archive(archive, *, recover=False, password=None, passwords=None,
              on_progress=None, is_cancelled=None) -> dict

info_archive(archive, *, verbose=False, password=None, passwords=None,
             include_blocks=False) -> list[dict]

cross_commit_references(archive, *, password=None, passwords=None) -> list[dict]

diff_archive(archive, start, end, *, password=None, passwords=None) -> dict

list_archive(archive, *, from_commit=None, to=None, commit_names=None,
             password=None, passwords=None, details=False) -> list[dict]

grep_archive(archive, file_filter, pattern, *, before=0, after=0, to=None,
             password=None, passwords=None, on_progress=None,
             is_cancelled=None) -> list[dict]
```

`check_archive` returns counts and recovery status. `info_archive` returns one
dictionary per commit; `verbose=True` adds file statistics and
`include_blocks=True` adds per-block statistics. `cross_commit_references`
returns dictionaries with `referencing_commit`, `source_commit`, and `path`.
`diff_archive` compares complete snapshots and returns `added`, `removed`, and
`changed` maps. `list_archive` returns TOC-entry dictionaries; commit selection
uses `from_commit`/`to` or `commit_names`, not both. `details=True` includes
metadata and compression estimates. `grep_archive` returns path-grouped line
records; its regex uses `fancy_regex` syntax. See
[searching archive files](./README.md#searching-archive-files) for result
fields, byte handling, and search limits.

## Extraction and custom metadata

```python
extract_archive(
    archive, destination, *, dry_run=False, from_commit=None, to=None,
    commit_names=None, password=None, passwords=None, collision="rename",
    existing="error", restore_metadata=False, restore_symlinks=False,
    allow_external_link_targets=False, restore_devices=False,
    strip_top_level=False, include_files=None, exclude_files=None,
    include_folders=None, exclude_folders=None,
    skip_unselected_frame_validation=False, validate_on_read=True,
    on_progress=None, is_cancelled=None, confirm_overwrite=None,
) -> dict

extract_archive_to_memory(
    archive, *, from_commit=None, to=None, commit_names=None,
    password=None, passwords=None, size_limit=None, offset=0,
    include_files=None, exclude_files=None,
    include_folders=None, exclude_folders=None,
) -> dict[str, bytes]

read_custom_metadata(archive, *, base=None) -> dict

update_custom_metadata(archive, *, set=None, remove=None, base=None) -> None
```

`extract_archive` returns `directories`, `files`, and `dry_run`; each file
record includes its archive path, size, block indices, and entry type. The
`collision` policy is `error`, `latest`, `first`, `rename`, or `ask`; `existing`
is `overwrite`, `skip`, `error`, or `ask`. `confirm_overwrite(prompt)` is used
for `ask` and must return `yes`, `no`, `always`, or `never`. Reparse/link targets
escaping the destination are rejected unless explicitly allowed. The frame
validation flags affect integrity checking and are documented in the
[README](./README.md#api). `extract_archive_to_memory` returns regular file
contents keyed by path; `offset` and `size_limit` apply to each file.

Custom metadata values are strings, signed integers, and finite floats (not
booleans). Passing `base` reads or updates metadata for a base/overlay pair.
Updates require unencrypted archives. `add_overlay`,
`read_custom_metadata_with_overlay`, and `update_overlay_custom_metadata` are
Python convenience wrappers around `add_archive`, `read_custom_metadata`, and
`update_custom_metadata`.

## Bounded byte-array operations

These operations process archive bytes without writing the input archive back
to disk and return new `bytes` for mutations/materialization:

```python
remove_archive_bytes(archive_bytes, paths, *, limits, password=None,
                     passwords=None, new_password=None,
                     aead="aes-256-gcm", encryption_scope="header-and-data",
                     on_progress=None, is_cancelled=None) -> bytes

rename_archive_bytes(archive_bytes, renames, *, limits, password=None,
                     passwords=None, new_password=None,
                     aead="aes-256-gcm", encryption_scope="header-and-data",
                     on_progress=None, is_cancelled=None) -> bytes

update_custom_metadata_bytes(archive_bytes, *, limits, set=None, remove=None,
                             password=None, passwords=None, new_password=None,
                             aead="aes-256-gcm",
                             encryption_scope="header-and-data",
                             on_progress=None, is_cancelled=None) -> bytes

remove_archive_commits_bytes(archive_bytes, commits, *, limits,
                             password=None, passwords=None,
                             on_progress=None, is_cancelled=None) -> bytes

update_commit_details_bytes(archive_bytes, commit, *, limits,
                            name=None, description=None,
                            remove_name=False, remove_description=False,
                            password=None, passwords=None,
                            on_progress=None, is_cancelled=None) -> bytes

change_archive_encryption_bytes(archive_bytes, from_id, to_id, mode, *,
                                limits, password=None, passwords=None,
                                new_password=None, aead="aes-256-gcm",
                                encryption_scope="header-and-data",
                                on_progress=None, is_cancelled=None) -> bytes

append_archive_bytes(base_bytes, overlay_bytes, *, limits, password=None,
                     passwords=None, new_password=None,
                     aead="aes-256-gcm", on_progress=None,
                     is_cancelled=None) -> bytes

join_archive_bytes(archive_bytes, from_id, to_id, *, limits, password=None,
                   passwords=None, new_password=None,
                   aead="aes-256-gcm",
                   encryption_scope="header-and-data",
                   on_progress=None, is_cancelled=None) -> bytes

extract_archive_bytes(archive_bytes, *, limits, max_total_size,
                      from_commit=None, to=None, commit_names=None,
                      password=None, passwords=None, include_files=None,
                      exclude_files=None, include_folders=None,
                      exclude_folders=None, on_progress=None,
                      is_cancelled=None) -> dict[str, bytes]

list_archive_bytes(archive_bytes, *, limits, from_commit=None, to=None,
                   commit_names=None, password=None, passwords=None,
                   on_progress=None, is_cancelled=None) -> list[dict]

read_custom_metadata_bytes(archive_bytes, *, limits, from_commit=None, to=None,
                           commit_names=None, password=None, passwords=None,
                           on_progress=None, is_cancelled=None) -> dict

list_commit_ids_bytes(archive_bytes, *, limits, on_progress=None,
                      is_cancelled=None) -> list[str]

resolve_commit_name_bytes(archive_bytes, name, *, limits, password=None,
                          passwords=None, on_progress=None,
                          is_cancelled=None) -> str

apply_selected_view_bytes(archive_bytes, target_bytes, *, limits,
                           from_commit=None, to=None, commit_names=None,
                           password=None, passwords=None, include_files=None,
                           exclude_files=None, include_folders=None,
                           exclude_folders=None, include_metadata=True,
                           include_special_entries=True, on_progress=None,
                           is_cancelled=None) -> bytes
```

All `limits` fields are required: `max_archive_bytes`, `max_commits`,
`max_total_header_size`, `max_frame_payload_size`,
`max_uncompressed_block_size`, `max_blocks`, `max_logical_header_size`,
`max_memory_kib`, `max_iterations`, `max_parallelism`, and
`max_total_kib_iterations`. `extract_archive_bytes` also requires
`max_total_size`. These limits constrain archive processing, not the Python
objects already allocated for the input/output byte arrays or JSON conversion.
See the [C bounded-operation reference](../czarlib/README.md#c-abi-and-error-handling)
for the exact bounds, history/password rules, and progress semantics.

## Streaming file APIs

```python
create_archive_from_streams(
    archive, inputs, *, block_size=8388608, compression_level=3,
    password=None, aead="aes-256-gcm", encryption_scope="header-and-data",
    directories=None, entries=None, entry_metadata=None,
) -> None

extract_file_to_stream(archive, path, output, *, to=None,
                       password=None, passwords=None) -> int

inspect_archive_stream(
    archive, operation, *, limits, max_total_size=None,
    from_commit=None, to=None, commit_names=None, password=None,
    passwords=None, include_files=None, exclude_files=None,
    include_folders=None, exclude_folders=None, name=None,
    target_bytes=None, include_metadata=True,
    include_special_entries=True, on_progress=None, is_cancelled=None,
)
```

`create_archive_from_streams` consumes `(archive_path, reader)` pairs from the
reader's current position and writes to an empty, seekable binary writer. It
does not deduplicate or capture filesystem metadata automatically. Its optional
`entries` and `entry_metadata` use Python dictionaries documented in the
[streaming section](./README.md#streaming-binary-files). `extract_file_to_stream`
streams a single regular file to the output's current position and returns the
number of bytes written. Both APIs leave streams open; callers own flushing and
closing them.

`inspect_archive_stream` operates on a caller-owned, seekable binary archive
stream and does not preserve its original position. `operation` is one of
`list`, `metadata`, `extract`, `commit_ids`, `resolve_name`, or `materialize`.
`limits` is required. Extraction requires `max_total_size`; name resolution
requires `name`; materialization requires `target_bytes`. It returns the same
kind of Python object as the corresponding bounded byte-array operation.

## Compressed and recoverable streams

### `CompressedStream`

```python
CompressedStream(stream, *, legacy=False, next_write=None, next_read=None)
```

Wraps a caller-owned binary transport with checksummed compressed blocks. The
object provides `read(size) -> bytes`, `write(data) -> int`, `flush() -> None`,
and `finish() -> underlying_stream`. Reads are capped at the maximum compressed
stream block size; writes may be partial. Call `flush()` before waiting for the
peer. `finish()` flushes and invalidates the wrapper without closing the
underlying stream. `last_written_block()`, `last_read_block()`, and
`next_write_block()` return `None` or `(stream_id: bytes, block_index: int)`.
Resume IDs require a 16-byte stream ID and are not acknowledgements; callers
must coordinate peer state and replay identical blocks. Legacy mode cannot be
resumed. Checksums do not encrypt or authenticate transport data.

### Recoverable transfers

```python
send_recoverable_stream(source, connector, *, max_reconnects=3,
                        reconnect_delay_ms=100) -> None

receive_recoverable_stream(destination, connector, *, max_reconnects=3,
                           reconnect_delay_ms=100) -> None
```

The source/destination and connector-provided streams are caller-owned. A
connector call must return a fresh bidirectional stream supporting synchronous
`read(size)`, `write(data)`, and `flush()`. Short reads/writes are supported.
Connection failures and EOF may be retried up to `max_reconnects`; other
callback exceptions are propagated. This uses the separate `ZARREC01` protocol,
not `CompressedStream`; it does not authenticate or encrypt the transport.
Acknowledgements mean written, not durable, and errors can leave partial
output. See the [streaming guide](../../doc/streaming.md#library-apis) for the
recovery contract.
