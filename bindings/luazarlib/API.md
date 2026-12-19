# luazarlib Lua API reference

`luazarlib` is a Lua 5.4 table API over `czarlib`. See the
[package README](./README.md) for build/install instructions and examples; the
[C API reference](../czarlib/API.md) describes the common operation schemas.

## Operations

```lua
local zar = require("luazarlib")
local result, err = zar.create_archive {
    archive = "backup.zar",
    paths = { "documents", "README.md" },
}
```

Named operation functions accept a request table and return a decoded result,
or `nil, error`. The generic `zar.execute(operation, request[, callbacks])`
uses the same interface. `zar.execute_json(operation, request_json[, callbacks])`
accepts JSON text and returns response JSON text. The named operations cover
create, add, remove, rename, overlay workflows, metadata, commit details, join,
undo, commit removal and encryption transforms, check, info, cross-commit
references, list, diff, grep, extraction, and (when enabled) export. The
`*_bytes` names expose the bounded byte-array operations listed in the
[C API reference](../czarlib/API.md).

Lua tables represent JSON objects and arrays. Use `zar.object({})` and
`zar.array({})` when an empty table must retain its JSON type. Use `zar.null`
for JSON null. JSON passwords may be strings or byte arrays made with
`zar.array`; the typed rename helper accepts Lua binary strings. JSON integer
precision is limited by the Lua build's integer representation. Do not log
password-bearing requests.

## Callback controls

Pass an optional final callbacks table with `on_progress(kind, message, value)`,
`is_cancelled()` and `confirm_overwrite(prompt)`. Event kinds `0..7` correspond
to the C progress event constants. Return `true` from cancellation to request
cancellation; overwrite decisions are `"yes"`, `"no"`, `"always"`, or
`"never"`. Callbacks execute serially on the calling Lua thread and must not
yield. Failures return `nil, error`; an operation can have already modified
output before a late callback error.

## Streaming and transport

- `create_archive_from_readers(archive, inputs, options)` writes from reader
  objects into an empty seekable archive.
- `extract_single_file_to_writer(archive, path, output, options)` streams a
  regular file and returns its byte count.
- `inspect_archive_stream(archive, operation, options[, callbacks])` runs
  bounded reader operations without loading the archive into memory.
- `compressed_stream(transport, mode, options)` returns an object with
  `read`, `write`, `flush`, `close`, and block checkpoint methods.
- `send_recoverable_stream` and `receive_recoverable_stream` implement the
  separate `ZARREC01` protocol with connector callbacks.

Streams are synchronous and caller-owned. Creation needs a seekable empty
archive, and inspection/extraction require a seekable archive at the start.
Flush and close caller streams explicitly; errors may leave partial output.
Compressed checksums do not authenticate or encrypt. See the
[README streaming section](./README.md#streaming) and
[streaming guide](../../doc/streaming.md) for callback shapes and
recovery limitations.
