# wasizarlib WASI component API reference

`wasizarlib` is a WASI Preview 2 component. Its `execute` export dispatches the
same JSON archive operations as `czarlib`; this page indexes the component
interfaces. See the [package README](./README.md) for component builds,
runtime setup, and detailed capability/stream contracts, and the
[C API reference](../czarlib/API.md) for operation schemas.

## JSON dispatcher

The WIT operation is:

```wit
execute: func(operation: string, request-json: string)
    -> result<string, string>;
```

`request-json` must be a JSON object. The result contains response JSON or an
operation error string. It supports the C JSON operation set, including
archive and overlay operations, custom metadata, commit history and encryption,
inspection, grep, and extraction. Paths are resolved within directories
preopened by the WASI runtime. Do not pass password-bearing requests to logs.

## Component worlds and optional interfaces

- `wasizarlib` exports JSON operations, typed commit removal/rename, streaming
  archive operations, and the compressed-stream resource. It imports the
  synchronous `streams` interface.
- `wasizarlib-recovery` additionally imports `recovery-streams` and exports
  `recoverable.send` / `recoverable.receive` for the `ZARREC01` protocol.
- `wasizarlib-controls` imports `archive-controls` and exports
  `controlled-operations` plus bounded reader operations.
- `wasizarlib-recovery-controls` combines the recovery and controls interfaces.
- The no-default-features legacy component exports JSON dispatch only.

The WIT definitions in [`wit/world.wit`](./wit/world.wit) are authoritative for
exact record and method signatures.

## Bounded reader API

The controls world exposes `bounded-operations.inspect-reader` and
`inspect-reader-with-controls`. Supported operations are `list`, `metadata`,
`extract`, `commit_ids`, `resolve_name`, and `materialize`; options use the C
reader API schemas and require limits, with `max_total_size` required for
extraction. The host supplies a seekable stream handle. It must keep the
source unchanged; its position is not preserved. The controls variant reports
I/O progress and supports cooperative cancellation, but not overwrite prompts.

## Streaming, compression, and recovery

The `streams` import provides bounded synchronous `read`, `write`, and `seek`
callbacks. Operations include `create-from-streams`,
`create-from-streams-with-entries`, and `extract-to-stream`; archive handles
must be seekable. Transfers are incremental and failure can leave partial
output. `open-compressed-stream` returns a stateful compressed/checksummed
resource with read/write/flush and block checkpoints. The transport is not
authenticated or encrypted. Recovery functions use a separate protocol and
host connector handles; they return transfer and cleanup errors independently.

For Node.js use, see the dedicated
[Node adapter API reference](./nodejs/API.md). For WIT host obligations,
memory bounds, and recovery guarantees, see the
[WASI README](./README.md#streaming) and
[streaming guide](../../doc/streaming.md).
