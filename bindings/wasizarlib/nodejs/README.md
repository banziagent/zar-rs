# @zar-rs/wasizarlib-node

For shared runtime and portability notes across bindings, see the
[bindings overview](../../../doc/bindings.md).

For Node.js methods, callback types, and streaming adapters, see the
[Node.js API reference](./API.md).

`inspectArchiveStream(archive, operation, options, callbacks)` performs bounded `list`,
`metadata`, `extract`, `commit_ids`, `resolve_name`, or `materialize` on a
synchronous seekable stream. Options match the C
reader API. The source must remain unchanged and its position is not preserved.
Optional progress and cancellation callbacks count actual bytes read, including
repeated reads, and cancel cooperatively at I/O boundaries. Overwrite callbacks
are rejected.

`executeWithCallbacks(operation, requestJson, callbacks)` supports synchronous
`onProgress(kind, message, value)`, `isCancelled()` and
`confirmOverwrite(prompt)` callbacks. `value` is a `BigInt`; confirmation
returns `"yes"`, `"no"`, `"always"` or `"never"`. Callback exceptions propagate
and reentering the component is not supported. See the
[C callback contract](../../czarlib/include/czarlib.h) for supported operations,
event meanings and partial-output caveats.

Node.js adapter for the ZAR WASI Preview 2 component. Requires Node.js 22.20
or later. The adapter uses Jco-generated JavaScript and the
`@bytecodealliance/preview2-shim` runtime.

`createFromStreams` accepts `directories`, `entries`, and `entry_metadata`
options using the [C streaming schema](../../czarlib/README.md#streaming).
Numeric metadata must be a JavaScript safe integer.
Streaming passwords and per-commit passwords accept UTF-8 strings or
`Uint8Array` (including `Buffer`). Request-object helpers and
`inspectArchiveStream` also accept these byte values. For raw `execute` and
`executeWithCallbacks` JSON, use integer arrays, e.g.
`password: Array.from(passwordBytes)`, since JSON does not encode `Uint8Array`
as an array automatically. See the
[C JSON password contract](../../czarlib/README.md#c-abi-and-error-handling).

The instance provides `createOverlayArchive`, `saveOverlayArchive`,
`combineArchives`, `addOverlay`, `removeOverlayEntries`,
`listArchiveWithOverlay`, `readCustomMetadataWithOverlay`, and
`updateOverlayCustomMetadata`. Each takes a request object and returns parsed
JSON using the [C request schemas](../../czarlib/README.md).

Build from this directory in a `zar-rs` checkout:

```sh
npm ci --include=optional
npm run build
npm test
npm pack
```

`npm run build` builds the Rust component and transpiles it for JavaScript.
The packed package includes those generated files and can be installed from
the resulting tarball.

Create an instance with only the directories it needs preopened:

```js
import { createWasizarlib } from "@zar-rs/wasizarlib-node";

const { execute } = await createWasizarlib({
  preopens: { "/data": "/srv/zar-data" },
});
const response = execute(
  "check_archive",
  JSON.stringify({ archive: "/data/backup.zar" }),
);
console.log(JSON.parse(response));
```

Operation errors are thrown. Archive paths must refer to configured preopens.
The adapter exposes no environment variables, arguments, or network access to
the component.

`diffArchive({ archive, start, end, password, passwords })` compares commit
snapshots and returns the decoded category maps described in the
[C diff schema](../../czarlib/README.md). Password fields are optional.
`updateCommitDetails(request)` edits commit details using the
[C request schema](../../czarlib/README.md).
`changeEncryptionForCommits(request)` re-encrypts only encrypted commits in a
range; `execute` exposes encrypted removal and join with the same C schemas.
Use `details: true` for list requests and `include_blocks: true` for info
requests; result fields follow the [C inspection schema](../../czarlib/README.md).
`removeArchiveCommits(archive, commits, { output, password, passwords })`
removes selected commit IDs and returns whether retained history was
replay-validated. The optional output path leaves the input unchanged.
Passwords may be strings (UTF-8) or `Uint8Array` values containing arbitrary
bytes. The `"default"` key in `passwords` is an alternative to `password`.

`renameArchiveEntries(archive, renames, { base, password, passwords, aead,
encryptionScope })` moves an array of `{ from, to }` archive paths in one
commit. `base` selects an overlay base. Passwords accept the same string and
byte-array forms as above; a supplied default also encrypts the new commit.
Callers own their password buffers.

## Searching archive files

For an existing `/srv/zar-data/backup.zar`, search `.txt` files with one line
of context before and after each match:

```js
import { createWasizarlib } from "@zar-rs/wasizarlib-node";

const { execute } = await createWasizarlib({
  preopens: { "/data": "/srv/zar-data" },
});
const files = JSON.parse(execute("grep_archive", JSON.stringify({
  archive: "/data/backup.zar",
  file_filter: "*.txt",
  pattern: "(?i)TODO|FIXME",
  before: 1,
  after: 1,
})));
for (const file of files) {
  for (const line of file.lines) {
    console.log(file.path, line.line_number, line.is_match, Buffer.from(line.bytes));
  }
}
```

`execute` is synchronous and throws on errors. Results are grouped by path;
files without matches are omitted. `line_number` is one-based, `is_match`
distinguishes matches from context, and `bytes` contains raw byte values
without the line terminator. The example uses a `Buffer` to preserve bytes
that may not be UTF-8. WASI searches are sequential. See the
[grep contract](../../czarlib/README.md#searching-archive-files) for glob,
regex, commit, encryption, integrity, and memory behavior.

## Synchronous streaming

`createFromStreams(archive, inputs, options)` and
`extractToStream(archive, path, output, options)` use host callbacks rather
than JSON-encoded file contents. A runnable file-backed example is included:

```sh
node examples/stream.mjs input.txt new-archive.zar new-output.txt
```

Inputs are `{ path, reader }` objects; `reader.read(maxBytes)` synchronously
returns a `Uint8Array` of at most `maxBytes` (empty means EOF). An output has
`write(bytes)` returning the number consumed; short writes are retried, zero
progress is an error. The archive object additionally implements `seek(pos)`,
where `pos` is `{ tag: "start" | "current" | "end", val: bigint }` and the
return value is the new absolute position as a nonnegative `bigint`. Creation
requires an empty, seekable writable archive; extraction requires a seekable
readable archive. Callbacks receive at most 64 KiB at a time; don't retain the
write buffer after returning. Each handle needs its own independent cursor.

Creation options use `{ encoding_options: { block_size, compression_level },
password, aead, encryption_scope }`. Defaults are 8 MiB, 3,
`"aes-256-gcm"`, and `"header-and-data"`; encryption is enabled only when
`password` is supplied. `block_size` must be 64 KiB–32 MiB (automatic size 0
is not supported); `compression_level` is -7 through 22. `aead` also accepts
`"chacha20-poly1305"`; scope accepts `"data"`, `"header"`, or
`"header-and-data"`. Extraction accepts `{ password, passwords, to }`:
`passwords` maps eight-digit hexadecimal commit IDs to passwords and can
contain `default` instead of `password`. `to` selects a commit; omitting it
uses the latest. A commit-specific password overrides the default.
`extractToStream` returns the extracted byte count as a `bigint`.

These are blocking callbacks, not Node `Readable`/`Writable` streams or Promise
APIs; async callbacks and reentrant component calls are unsupported. Errors
are thrown, and an error can leave a partial archive or output. The caller
must flush and close streams and clean up partial files. Callback streams are
explicit host-granted capabilities outside the WASI preopen sandbox; `execute`
continues to use only preopened paths. Streaming bounds data transfers, not
archive indexes, compression block/workspace, or header memory. See the
[component documentation](../README.md#streaming) for commit and integrity
semantics.

### Compressed transport

`openCompressedStream(transport, options)` wraps synchronous host callbacks
in checksummed compressed blocks. `transport.read(maxBytes)` and
`transport.write(bytes)` follow the callback contract above; a writable
transport must also provide synchronous `flush()` returning `undefined`.
Capabilities default to the methods present and can be restricted with
`{ readable: false, writable: false }` (at least one must remain enabled).

```js
const stream = zar.openCompressedStream(transport, { readable: false });
try {
  const count = stream.write(Buffer.from("hello"));
  // Retry any bytes after count; each call accepts at most 1 MiB.
  stream.flush();
  const last = stream.lastWrittenBlock();
} finally {
  stream.close();
}
```

`read(maxBytes)` returns at most 1 MiB (empty means EOF or a zero-size
request), and `write(bytes)` can return a short count. `flush()` emits pending
blocks and then calls the host transport's `flush()`. `close()` is idempotent
and releases the resource without flushing or closing the transport. Callbacks
and resource methods must not reenter the same component instance.

`lastWrittenBlock()`, `lastReadBlock()`, and `nextWriteBlock()` return
`undefined` or `{ streamId: Uint8Array, blockIndex: number }`; the stream ID
contains 16 bytes. Resume with `{ nextWrite, nextRead }`, or choose
`{ legacy: true }` for the older format without IDs or ID-based resume.
Last-written means accepted by the host callback, not acknowledged or durable;
last-read advances only when the entire block has been delivered. If the host
flush fails, further writes and flushes are rejected: discard the wrapper,
coordinate the next checkpoint with the peer, and replay identical data and
boundaries on a new transport. The last emitted block may need replay even if
`nextWriteBlock()` has advanced. Recovery is not automatic. Checksums detect
corruption but provide neither authentication nor encryption. See the
[recovery contract](../../../doc/streaming.md#library-apis).

### Recoverable transfer

`sendRecoverableStream(source, connector, options)` and
`receiveRecoverableStream(destination, connector, options)` use `ZARREC01`,
not `openCompressedStream`. The connector is a synchronous function returning
a fresh transport with `read`, `write`, `flush`, and `close` methods. Flush
and close must return `undefined`. Each returned transport is closed exactly
once before reconnecting or returning; connector failures must clean up their
own resources. The source and destination remain open and are not flushed.

`{ maxReconnects: 3, reconnectDelayMs: 100 }` are the defaults; the delay is a
nonnegative safe integer or u64 `bigint`. Errors with standard Node codes
`EPIPE`, `ECONNABORTED`, `ECONNRESET`, `ECONNREFUSED`, `ENOTCONN`,
`ETIMEDOUT`, `EAGAIN`, or `EWOULDBLOCK` are retryable. Alternatively, throw
`new RecoveryError(kind, message)` for one of `unexpected-eof`, `broken-pipe`,
`connection-aborted`, `connection-reset`, `connection-refused`,
`not-connected`, `timed-out`, or `would-block`. Other errors are fatal.
Connection EOF is retryable; source and destination errors are not.

Callback errors are propagated. If close fails, an `AggregateError` contains
the transfer failure (if any) followed by close errors. Callbacks are blocking
and must not return Promises or reenter the instance. Host connections are
explicit capabilities outside WASI preopens; authenticate the same peer on
every attempt and set timeouts. Checksums do not encrypt or authenticate data.
Failures may leave partial output. Acknowledgements mean written, not durable,
and losing the final acknowledgement leaves completion uncertain.

The WASI operation dispatcher supports archive-level custom key/value metadata:

```js
execute(
  "update_custom_metadata",
  JSON.stringify({
    archive: "/data/backup.zar",
    set: { project: "example", revision: 3 },
  }),
);
const metadata = JSON.parse(
  execute("read_custom_metadata", JSON.stringify({ archive: "/data/backup.zar" })),
);
```

Read returns a JSON object; update takes a `set` object and/or `remove` array
and appends a metadata-only commit. Values are strings, signed integers, or
finite numbers, and updates require an unencrypted archive.
