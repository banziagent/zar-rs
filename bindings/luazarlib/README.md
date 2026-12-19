# luazarlib

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

For the Lua table API, callback arguments, and streaming methods, see the
[Lua API reference](./API.md).

JSON operation and stream options accept arbitrary passwords as byte arrays:
use `zar.array { 255, 0, 128 }` for `password`, `new_password`, or a value in
`passwords`. Strings remain UTF-8 JSON strings; the typed rename API accepts
binary Lua strings directly. See the
[C JSON password contract](../czarlib/README.md#c-abi-and-error-handling).

Lua 5.4 bindings for ZAR, using the [`czarlib` C ABI](../czarlib/README.md).
The table API exposes all C JSON operations, including archive creation,
history, metadata, encryption, checking, listing, grep, and extraction. Seekable
archive streams and individual file readers and writers are also supported.
Overlay functions `create_overlay_archive`, `save_overlay_archive`,
`combine_archives`, `add_overlay`, `remove_overlay_entries`,
`list_archive_with_overlay`, `read_custom_metadata_with_overlay`, and
`update_overlay_custom_metadata` use the [C request schemas](../czarlib/README.md).
List requests accept `details = true` and info requests accept
`include_blocks = true` for the shared detailed inspection results.

## Requirements and build

The provided Makefile targets Linux. Install a C compiler, `make`, `pkg-config`,
Lua 5.4 with 64-bit integers and development headers, and
[dkjson](https://dkolf.de/dkjson-lua/) for Lua 5.4. On Ubuntu:

```sh
sudo apt-get install build-essential pkg-config lua5.4 liblua5.4-dev lua-dkjson
cargo build -p czarlib
make -C bindings/luazarlib
make -C bindings/luazarlib test
```

`czarlib` is loaded dynamically, so its shared library must remain available.
From the repository root, run an example with:

```sh
export LUA_PATH="$PWD/bindings/luazarlib/?.lua;;"
export LUA_CPATH="$PWD/bindings/luazarlib/build/?.so;;"
export LD_LIBRARY_PATH="$PWD/target/debug${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
lua5.4 bindings/luazarlib/examples/basic.lua backup.zar README.md
lua5.4 bindings/luazarlib/examples/stream.lua
```

The basic example creates a new archive and fails if it already exists. The
streaming example uses temporary files. For a release native library, build
`cargo build --release -p czarlib` and pass `CZARLIB_DIR=../../target/release` to
`make`; also point `LD_LIBRARY_PATH` at `target/release`.

## Table and JSON APIs

```lua
local zar = require("luazarlib")
local result, err = zar.create_archive {
    archive = "backup.zar",
    paths = { "documents", "README.md" },
    password = "obtain-this-securely",
    aead = "chacha20-poly1305",
    encryption_scope = "header-and-data",
}
assert(result, err)
local entries = assert(zar.list_archive { archive = "backup.zar", password = "obtain-this-securely" })
for _, entry in ipairs(entries) do print(entry.path) end
```

Each named operation accepts a request table and returns a decoded response,
or `nil, error_message` on encoding or operation failure. The operation names
and request and response fields are documented in the
[`czarlib` guide](../czarlib/README.md#c-abi-and-error-handling). They are:
`create_archive`, `add_archive`, `remove_archive`, `read_custom_metadata`,
`update_custom_metadata`, `update_commit_details`, `join_archive`, `undo_archive`,
`encrypt_archive_commits`, `change_encryption_for_commits`, `decrypt_archive_commits`, `check_archive`,
`info_archive`, `cross_commit_references`, `list_archive`, `diff_archive`, `grep_archive`, `extract_archive`,
`extract_archive_to_memory`, and `export_archive` when `czarlib` is built with
the `archive-export` feature.

`execute(operation, request)` supports the same table interface.
`execute_json(operation, request_json)` instead accepts and returns JSON
strings and returns `nil, error_message` on operation failure. Invalid argument
types and strings containing NUL raise Lua errors. JSON inputs and paths must
be UTF-8. Passwords in requests are plaintext: do not log them.

The named operations, `execute`, and `execute_json` accept an optional final
callbacks table with `on_progress(kind, message, value)`, `is_cancelled()`
(returning a boolean), and `confirm_overwrite(prompt)` (returning `"yes"`,
`"no"`, `"always"`, or `"never"`). Event kinds 0 through 7 match the
`czarlib_progress_event` constants; summary messages contain JSON. Values are
integers in operation-dependent units, usually bytes but paths for removal;
values outside Lua's integer range produce an error. Callbacks run serially on
the calling Lua thread and must not yield. Callback errors are returned as
`nil, error`, preserving the error object. Cancellation is cooperative and
partial output or changes can remain after an error.

`join_archive_bytes` accepts an archive as a numeric byte array and returns
the joined archive in the same form. Its required limits and encrypted-history
requirements are described in the [C JSON schema](../czarlib/README.md).
`extract_archive_bytes` uses the same limits and input representation, and
requires `max_total_size` to bound the selected output.
`list_archive_bytes`, `read_custom_metadata_bytes`, `remove_archive_bytes`,
`rename_archive_bytes`, and `update_custom_metadata_bytes` use the same
required limits; mutations return a new byte array.
`remove_archive_commits_bytes` and `update_commit_details_bytes` rewrite
snapshots while preserving encrypted history.
`change_archive_encryption_bytes` accepts `encrypt`, `reencrypt`, or `decrypt`
as its `mode` and requires the same limits.
`append_archive_bytes` appends a single unencrypted overlay commit, optionally
encrypting it.
`inspect_archive_stream(stream, operation, options, callbacks)` performs bounded `list`,
`metadata`, `extract`, `commit_ids`, `resolve_name`, or `materialize` directly
on a seekable stream. Extraction requires
`options.max_total_size`. Keep the source unchanged during the call; its
position is not preserved.
Optional `on_progress` and `is_cancelled` callbacks report actual bytes read,
including repeated reads, and support cooperative cancellation at I/O
boundaries. Overwrite callbacks are rejected.
The same callback arguments are supported by `join_archive_bytes`,
`extract_archive_bytes`, `list_archive_bytes`, `read_custom_metadata_bytes`,
`list_commit_ids_bytes`, `resolve_commit_name_bytes`, `apply_selected_view_bytes`,
`remove_archive_bytes`, `rename_archive_bytes`, `update_custom_metadata_bytes`,
`remove_archive_commits_bytes`, `update_commit_details_bytes`,
`change_archive_encryption_bytes`, and `append_archive_bytes`.

`remove_archive_commits(archive, commits, options)` removes selected commit
IDs. It returns a boolean indicating replay validation, or `nil, error` on
failure. `options` may contain `output`, `password`, and `passwords`; without
`output`, the input is replaced. A successful result can be `false`.

`rename_archive_entries(archive, renames, options)` moves a nonempty array of
`{from = "old", to = "new"}` archive paths in one commit. `options.base`
selects an overlay base. `options.password` is a binary Lua string used to
unlock history and encrypt the new commit; `options.passwords` maps commit IDs
to history password strings. Its `default` key is an alternative to `password`.
`options.aead` and `options.encryption_scope` select encryption settings.
Lua strings are immutable; callers are responsible for password lifetime.

Lua `nil` cannot represent JSON null in a table; use `zar.null`. Null responses
also decode to that sentinel. Nonempty sequential tables encode as arrays.
Use `zar.array({})` for an empty JSON array and `zar.object({})` for an empty
JSON object; the top-level request and options are always objects. JSON
responses use dkjson's table representations; `extract_archive_to_memory`
returns numeric byte arrays, not Lua strings. Lua's numeric representation can
lose precision for JSON integers outside its signed integer range.

## Searching archive files

Search an existing `backup.zar` with one line of context on each side:

```lua
local zar = require("luazarlib")
local files = assert(zar.grep_archive {
    archive = "backup.zar",
    file_filter = "*.txt",
    pattern = "(?i)TODO|FIXME",
    before = 1,
    after = 1,
})
for _, file in ipairs(files) do
    for _, line in ipairs(file.lines) do
        print(file.path, line.line_number, line.is_match, table.concat(line.bytes, ","))
    end
end
```

The table API returns decoded results or `nil, error_message`. Results are
grouped by archive path and omit files without matches; `line_number` is
one-based, `is_match` distinguishes matches from context, and `bytes` is a
numeric table of raw bytes without the line terminator, not necessarily
UTF-8 text. See the
[grep contract](../czarlib/README.md#searching-archive-files) for glob,
regex, commit, encryption, integrity, and memory behavior.

## Streaming

```lua
local archive = assert(io.open("stream.zar", "w+b"))
local input = assert(io.open("input.bin", "rb"))
assert(zar.create_archive_from_readers(archive, {
    { path = "data/input.bin", reader = input },
}, { block_size = 65536 }))
assert(archive:flush())
local output = assert(io.open("output.bin", "wb"))
local count = assert(zar.extract_single_file_to_writer(archive, "data/input.bin", output))
assert(output:close())
assert(input:close())
assert(archive:close())
```

Creation requires an initially empty writable and seekable archive, not opened
in append mode. Each input names a regular file and supplies a reader.
Extraction requires a readable and seekable archive and a writer. Lua file
handles work directly; custom stream objects must provide these methods:

- `read(max_bytes)` returns a string of at most `max_bytes` bytes, or `nil`
  (or an empty string) at EOF; return `nil, message` or raise on error.
- `write(bytes)` returns a byte count (short writes are retried), or `true`
  or a stream object to indicate that all bytes were accepted. Return
  `nil, message` or raise on error.
- `seek(whence, offset)` returns the resulting nonnegative absolute position.
  `whence` is `set`, `cur`, or `end`, as with Lua file handles.

Creation returns `true` or `nil, error`. Extraction returns the byte count or
`nil, error, bytes_written`; a failure may leave partial output. Callbacks run
synchronously and must not yield. The caller owns, flushes, and closes all
streams. Do not modify the archive during extraction.

Options are the same as the C streaming API: `block_size`,
`compression_level`, `password`, `aead`, and `encryption_scope` for creation,
and `password`, `passwords`, and `to` for extraction. The nested
`encoding_options` form is also accepted. `directories`, `entries`, and
`entry_metadata` use the [C streaming schema](../czarlib/README.md#streaming).
Streaming does not deduplicate or capture filesystem metadata automatically.
See the [C streaming guide](../czarlib/README.md#streaming)
for block-size and integrity constraints.

`zar.compressed_stream(transport, mode, options)` creates a compressed transport
over a caller-owned Lua file or stream object. `mode` is `"r"`, `"w"`, or
`"rw"` (the default). Writable transports must also provide `flush()`, returning
success or `nil, message`. The wrapper offers `read(size)`, `write(bytes)`,
`flush()`, and `close()`; methods return `nil, error` on failure. Reads return
at most 1 MiB and `""` at EOF; writes can be partial. Flush emits buffered
blocks and flushes the transport. Close and garbage collection do not flush or
close it. Callbacks must not yield or reenter the wrapper.

`last_written_block()`, `last_read_block()`, and `next_write_block()` return
`nil` when absent or a table with a 16-byte binary `stream_id` and integer
`block_index`. Pass these tables as `options.next_write` and `options.next_read`
to resume identified streams, or set `options.legacy = true` for the older
format without IDs. Resume requires caller-coordinated acknowledgements and
identical replay; checksums do not authenticate or encrypt data. See the
[streaming guide](../../doc/streaming.md) for recovery details.

### Recoverable transfer

`zar.send_recoverable_stream(source, connector, options)` and
`zar.receive_recoverable_stream(destination, connector, options)` transfer
bytes using the `ZARREC01` protocol, which is not compatible with
`compressed_stream`. `source` provides `read`, and `destination` provides
`write` as described above; neither is closed or flushed by the binding.

The connector is called without arguments and returns a fresh bidirectional
transport with `read`, `write`, `flush`, and `close` methods. Each successful
connection is closed exactly once before reconnecting or returning. Connector
failures must clean up any resources they created. All callbacks are
synchronous and must not yield. Short reads and writes are supported. `flush`
and `close` must return a success value, or `nil, message` on failure.

Connector and transport failures may return `nil, message, kind`; a missing
kind is fatal. The retryable kinds are `unexpected-eof`, `broken-pipe`,
`connection-aborted`, `connection-reset`, `connection-refused`,
`not-connected`, `timed-out`, and `would-block`. Unknown kinds and raised
errors are fatal. An ordinary EOF on a transport is retryable; source and
destination errors are never retried. `options.max_reconnects` defaults to 3
total retries and `options.reconnect_delay_ms` to 100 milliseconds; both must
be nonnegative integers.

Success returns `true`. Failure returns `nil, error`; if any connection close
fails, a third result contains an array of cleanup errors. If the transfer
succeeded but cleanup failed, the result is `nil, "recovery connection cleanup
failed", errors`. A failed transfer can leave partial output.

Authenticate the same peer on every connection and configure timeouts.
Checksums do not encrypt or authenticate the transport. Recovery state exists
only during the call; acknowledgements mean written, not durable, and losing
the final acknowledgement leaves completion uncertain.
