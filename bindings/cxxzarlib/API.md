# cxxzarlib C++ API reference

`cxxzarlib` is a C++14-compatible wrapper for the ZAR CXX bridge and the C
streaming ABI. This reference summarizes its public surface; see the
[package README](./README.md) for compile commands and examples, and the
[czarlib API reference](../czarlib/API.md) for JSON operation schemas.

## JSON dispatcher

The generated bridge header declares:

```cpp
namespace cxxzarlib {
rust::String execute_json(rust::Str operation, rust::Str request_json);
}
```

Requests and response values use the same JSON operation names, fields, and
schemas as `czarlib`. The request must be a JSON object. Malformed requests,
operation errors, and archive errors throw `rust::Error`; input strings are not
retained. Password-bearing requests contain plaintext secrets and should not be
logged. The full operation list and schemas are in the
[C API reference](../czarlib/API.md).

## Typed operations and controls

`remove_archive_commits(archive, commits, options)` removes selected commit IDs
and reports whether retained history was replay-validated.
`rename_archive_entries(archive, renames, options)` applies a nonempty list of
`ArchiveRename { from, to }` paths in one commit. `RemoveCommitsOptions`,
`RenameOptions`, and `CommitPassword` distinguish missing values from empty
passwords and support arbitrary password bytes. Callers own and clear those
buffers.

Include `cxxzarlib/controls.hpp` for:

- `execute_json_with_callbacks(operation, request, callbacks)`
- `ArchiveCallbacks`, containing optional progress, cancellation, and overwrite
  callbacks
- `ProgressEvent` and `OverwriteDecision`

Callbacks may run concurrently on native worker threads. Exceptions are
re-thrown after the operation returns. Bounded-reader calls do not support
overwrite confirmation.

## Streams and transport

Include `cxxzarlib/stream.hpp` for:

- `StreamInput` and `create_archive_from_readers(std::ostream&, inputs, options)`
- `extract_single_file_to_writer(std::istream&, path, std::ostream&, options)`
- `inspect_archive_stream(std::istream&, operation, options[, callbacks])`
- `CompressedStream`, `StreamBlockId`, and block checkpoint accessors
- `send_recoverable_stream` / `receive_recoverable_stream`,
  `RecoveryConnection`, `RecoveryConnector`, `StreamRecoveryOptions`, and
  `RecoveryError`

Archive streams are seekable: creation requires an initially empty archive and
inspection/extraction expect position zero. Readers and outputs are
caller-owned; errors can leave partial output. Compressed transport checksums
do not provide encryption or authentication. Recoverable transfer uses the
separate `ZARREC01` protocol. See the
[streaming guide](../../doc/streaming.md) for detailed limits, retry rules, and
ownership semantics.
