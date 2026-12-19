# @zar-rs/wasizarlib-node API reference

The Node.js package runs the WASI Preview 2 component through Jco and the
Preview 2 shim. See the [Node README](./README.md) for installation and build
instructions, and the [WASI API reference](../API.md) for component worlds and
the shared JSON operation contract.

## Instance and JSON calls

```js
import { createWasizarlib } from "@zar-rs/wasizarlib-node";

const zar = await createWasizarlib({
  preopens: { "/data": "/srv/zar-data" },
});
const response = zar.execute(
  "check_archive",
  JSON.stringify({ archive: "/data/backup.zar" }),
);
```

`createWasizarlib({ preopens })` creates an isolated instance. Its `execute`
accepts an operation name and JSON object string and returns a JSON response
string; operation errors are thrown. Archive file paths must stay within
preopened directories. The component receives no environment variables,
arguments, or network access.

The instance also provides `executeWithCallbacks`, overlay helpers,
`diffArchive`, `updateCommitDetails`, `changeEncryptionForCommits`,
`removeArchiveCommits`, and `renameArchiveEntries`. Request-object helpers
return parsed JSON values. Password options for typed helpers accept UTF-8
strings or `Uint8Array`; raw JSON requests must represent byte passwords as
integer arrays. See the [C API reference](../../czarlib/API.md) for operation
fields and outputs.

## Callbacks and bounded reader

`executeWithCallbacks(operation, requestJson, callbacks)` accepts synchronous
`onProgress(kind, message, value)`, `isCancelled()`, and
`confirmOverwrite(prompt)` callbacks. `value` is a `BigInt`; overwrite returns
`"yes"`, `"no"`, `"always"`, or `"never"`. Callback exceptions propagate.
Calls cannot reenter the same instance.

`inspectArchiveStream(archive, operation, options[, callbacks])` performs
bounded reader operations on a synchronous, seekable stream. Progress reports
bytes actually read; cancellation is cooperative at I/O boundaries. The
archive must stay unchanged and its position is not restored. Overwrite
callbacks are unsupported for this API.

## Stream APIs

- `createFromStreams(archive, inputs, options)` consumes `{ path, reader }`
  objects with synchronous `reader.read(maxBytes) -> Uint8Array` callbacks.
- `extractToStream(archive, path, output, options)` streams a selected regular
  file to a host writer and returns a `bigint` byte count.
- `openCompressedStream(transport, options)` provides bounded `read`/`write`,
  `flush`, checkpoint accessors, and `close`.
- `sendRecoverableStream` / `receiveRecoverableStream` use a fresh synchronous
  host transport connector and optional retry settings.

Callback I/O is blocking (not Promise-based); handles need independent cursors
and must not reenter the instance. The preopen sandbox applies to path-based
operations; explicit stream callbacks are separate host-granted capabilities.
Compressed and recoverable streams use separate protocols. Neither provides
transport encryption or peer authentication. See the
[Node README](./README.md#synchronous-streaming) and
[streaming guide](../../../doc/streaming.md).
