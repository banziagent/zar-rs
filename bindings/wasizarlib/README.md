# wasizarlib

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

For WIT worlds, exported operations, and host interfaces, see the
[WASI API reference](./API.md).

The control-enabled component exports `bounded-operations.inspect-reader` for
bounded `list`, `metadata`, `extract`, `commit_ids`, `resolve_name`, and
`materialize` over a seekable host stream. Options
match the C reader API. The source must remain unchanged and its position is
not preserved; extraction requires `max_total_size`.
`inspect-reader-with-controls` adds progress and cooperative cancellation at
I/O boundaries; advance events count actual bytes read, including repeated reads.
The callback-enabled JSON dispatcher also supports bounded byte inspection,
materialization, joining, and mutations; see the [C callback contract](../czarlib/include/czarlib.h)
for the operation list.

The optional `controls` feature adds the `archive-controls` host interface and
the `controlled-operations` export in a separate world, preserving the existing
worlds. Build with `--features controls` for recovery and controls, or
`--no-default-features --features controls` for streaming and controls without recovery.
Host callbacks are synchronous and scoped to the operation; failures are
returned and cancellation is cooperative. See the [WIT definition](./wit/world.wit)
and [C callback contract](../czarlib/include/czarlib.h) for event kinds,
supported operations and partial-output caveats.

`wasizarlib` packages the `zarlib` archive operations as a WebAssembly Component
Model component targeting WASI Preview 2. Its WIT interface exports an
`execute` function that accepts an operation name and a JSON request and returns
a JSON response or an error. The operation names and request/response schemas
match [`czarlib`](../czarlib/README.md), so all archive operations are available
without introducing a second API implementation, including the
`encrypt_archive_commits`, `change_encryption_for_commits`, and
`decrypt_archive_commits` range operations. As
with the other bindings, `create_archive` and `add_archive` requests may include
`.zip`, `.7z`, `.tar`, `.tar.gz`, or `.tgz` paths; source entry paths are
imported into the resulting ZAR. Encrypted ZIP/7z/RAR sources are not
supported by this WASI component; ZIP/7z links are not supported. TAR symbolic links are preserved where the host supports them,
hard links are imported as regular files, and TAR special entries are not
supported.

The JSON dispatcher also exposes `add_overlay`, `remove_overlay_entries`,
`list_archive_with_overlay`, overlay metadata, and `combine_archives` using
the [C request schemas](../czarlib/README.md).

Use `execute("cross_commit_references", requestJson)` to enumerate references.
The request, result, and `info_archive` reference counts use the C JSON schema.
`execute("grep_archive", requestJson)` searches files sequentially using the
same request and byte-array result schema as `czarlib`.
`execute("diff_archive", requestJson)` compares commits using the
[C diff schema](../czarlib/README.md).
`execute("update_commit_details", requestJson)` edits commit details using the
[C request schema](../czarlib/README.md).
List requests accept `details: true` and info requests accept
`include_blocks: true` for the same detailed inspection results.

The WASI operation interface supports archive-level custom key/value metadata
through `read_custom_metadata` and `update_custom_metadata`. Call
`execute("read_custom_metadata", "{\"archive\":\"/data/backup.zar\"}")` to
read it, and
`execute("update_custom_metadata", "{\"archive\":\"/data/backup.zar\",\"set\":{\"project\":\"example\",\"revision\":3}}")`
to set values.

Read returns a JSON object; update takes a `set` object and/or `remove` array
and appends a metadata-only commit. Values are strings, signed integers, or
finite numbers, and updates require an unencrypted archive.

## Build

Install the WASI Preview 2 target and build the component from the repository
root. The build also needs `clang` to compile the native Zstandard dependency
for WASI:

```sh
rustup target add wasm32-wasip2
cargo build --release --locked -p wasizarlib --target wasm32-wasip2
```

The component is written to
`target/wasm32-wasip2/release/wasizarlib.wasm`. The default component exports
JSON operations, streaming, and recoverable transfer. Hosts must supply both
`streams` and `recovery-streams` imports, even if they only use JSON operations.
The `controls` feature remains optional.

Existing JSON-only hosts can use the separate legacy component. To build it:

```sh
cargo build --release --locked -p wasizarlib --no-default-features --target wasm32-wasip2
```

For streaming without recovery imports:

```sh
cargo build --release --locked -p wasizarlib --no-default-features --features streaming --target wasm32-wasip2
```

Each build overwrites the same output path. Release archives contain the default
component as `wasizarlib.wasm` and `wasizarlib-recovery.wasm`, the JSON-only
component as `wasizarlib-legacy.wasm`, the streaming-only component as
`wasizarlib-streaming.wasm`, and the default plus controls as
`wasizarlib-recovery-controls.wasm`. The default filename previously referred to
the JSON-only component; existing hosts should switch to the legacy filename.

The streaming component additionally exports typed `remove-archive-commits`,
accepting arbitrary password bytes and returning whether retained history was
replay-validated. The legacy component keeps its JSON-only interface.
It also exports typed `rename-archive-entries`: each `archive-rename` record
has `source` and `destination` archive paths. `base` selects an overlay, and
passwords are byte lists. A supplied default password both unlocks history and
encrypts the new commit; the algorithm and scope default to AES-256-GCM and
header-and-data.

JSON operations, including the legacy component and bounded readers, accept
password byte arrays as described in the
[C JSON password contract](../czarlib/README.md#c-abi-and-error-handling).
For streaming, `create-from-streams-bytes` and `extract-to-stream-bytes`
accept arbitrary byte passwords; the original string-based functions remain
available.

## Node.js

Node.js does not run this Preview 2 component through its built-in
`node:wasi` API, which implements Preview 1. The [`nodejs`](./nodejs/)
integration uses Bytecode Alliance Jco to transpile the component and the
Preview 2 shim to run it. It requires Node.js 22.20 or later, Rust with the
`wasm32-wasip2` target, and `clang`.

From `bindings/wasizarlib/nodejs`:

```sh
npm ci --include=optional
npm run build
npm test
```

To create an installable npm tarball after building:

```sh
npm pack
npm install ./zar-rs-wasizarlib-node-0.22.0.tgz
```

The Node API creates an independent WASI instance for each caller. Grant file
access only through explicit preopens:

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

The exported function returns the response JSON string and throws on operation
errors. Archive paths must refer to preopened directories. The shim's
filesystem capabilities are enforced per instance; do not preopen directories
the component does not need.

## Searching archive files

Give the component a preopen containing `backup.zar`, then invoke its WIT
`execute` export with operation `grep_archive` and this JSON request:

```json
{"archive":"/data/backup.zar","file_filter":"*.txt","pattern":"(?i)TODO|FIXME","before":1,"after":1}
```

The WIT result contains a JSON response or an error. Search is sequential on
WASI and returns completed results grouped by archive path, omitting files
without matches. Each line has a one-based `line_number`, raw `bytes` as a
numeric array without the terminator, and `is_match` distinguishing matches
from context. Do not assume the bytes are UTF-8. For an executable Node.js
example and preopen setup, see the
[Node adapter grep example](./nodejs/README.md#searching-archive-files).
The shared [grep contract](../czarlib/README.md#searching-archive-files)
describes glob and regex syntax, commits, encryption, integrity, and memory.

## Streaming

The default component imports
`zar:wasizarlib/streams` and exports
`create-from-streams`, `create-from-streams-with-entries`, and
`extract-to-stream`. The host assigns operation-local
u32 handles and implements synchronous `read`, `write`, and `seek` callbacks.
Each read and write request is at most 64 KiB; reads return up to the requested
count (empty means EOF), writes return the number consumed (including short
writes), and seek returns the new absolute u64 position. Callback errors are
returned as operation errors. A zero-byte write cannot make progress and fails.
Hosts must honor the requested bounds, keep handles valid during the call, and
provide an independently positioned stream for each handle. They must not
reenter the same component instance from a callback.
Hosts must provide this import when instantiating the default or streaming
component, even if they only use `execute`; the JSON-only legacy build does not
require it. The Node adapter supplies the import.

Creation requires an initially empty, seekable, writable archive (not append
mode); its input readers need not seek. It creates one new commit (`00000001`)
of regular files, validates archive-relative paths, and does not deduplicate or
capture filesystem metadata automatically. `create-from-streams-with-entries`
accepts JSON `directories`, `entries`, and `entry_metadata` using the
[C streaming schema](../czarlib/README.md#streaming); the original operation
remains available. Extraction needs a seekable, readable ZAR and a
writable output. It reads the selected file as of `to`, or the latest commit
when omitted. Locked headers through that commit cause an error. The default
password applies to all commits unless overridden by a commit-specific password.
All streams start at archive offset zero as needed; the archive must not change
during an operation.

The default component enables `foreign-archives` and `encryption`, including
external-format import/export and the supported encryption operations. The
`archive-export` feature remains a compatibility alias for `foreign-archives`.
Builds using `--no-default-features`, including the legacy JSON-only and minimal
streaming examples above, omit these capabilities unless they are selected
explicitly. For example, add `--features foreign-archives,encryption` to retain
them; add `streaming` or `controls` as needed. External-format export uses the
same `export_archive` JSON request schema as
[`czarlib`](../czarlib/README.md). Disabled operations report explicit feature
errors rather than silently treating foreign inputs as plain files.

Only the streamed file data is bounded; archive metadata, indexes, the
configured compression block (64 KiB–32 MiB), and compression/encryption
workspace consume additional memory. Calls are synchronous, not asynchronous
WASI I/O, so slow hosts block the calling thread. Partial archives or outputs
may remain after any error; callers own flushing, closing, and cleanup. Avoid
logging passwords. Unlike `execute` paths, host-provided handles represent
explicit capabilities chosen by the host and are not restricted by WASI
preopens. The existing path-based API remains sandboxed by its preopens.

The Node adapter exposes `createFromStreams` and `extractToStream`; see
[`nodejs/README.md`](./nodejs/README.md) and the runnable
[`nodejs/examples/stream.mjs`](./nodejs/examples/stream.mjs).

### Compressed transport

The streaming world also exports `open-compressed-stream` and a stateful
`compressed-stream` resource for checksummed compressed transport blocks.
The host resolves its handle for every resource method, and must keep the
underlying transport and its independent position alive until the resource is
dropped. Reads return at most 1 MiB; writes accept at most 1 MiB and may be
short. `flush` emits buffered blocks, but the host must separately flush its
transport. If that flush fails, discard the resource and reconnect using a
coordinated checkpoint; do not continue writing on it. Dropping the resource
does not flush or close the transport.

Block IDs have a 16-byte stream ID and a u32 index. The last read ID is
reported only after the entire decoded block has been delivered. The last
written ID indicates that the block reached the host callback, not that it was
flushed, received, or persisted. Resume requires both peers to agree on the
next IDs, discard partial delivery, and replay identical data with identical
block boundaries. In particular, after a host flush failure, the last written
block may need replay; `next-write-block` alone is not an acknowledgement.
Legacy streams omit IDs and cannot resume using them. Checksums do not
authenticate or encrypt data. See the [recovery contract](../../doc/streaming.md#library-apis).

### Recoverable transfer

The default `recovery` feature selects the `wasizarlib-recovery` world, which includes
the streaming world and additionally imports `recovery-streams` and exports
`recoverable.send` and `recoverable.receive`. It uses `ZARREC01`, not the
compressed-stream resource. Source and destination are ordinary stream
handles; a connector handle identifies a host connector that returns a fresh
bidirectional connection handle. The host implements recovery `read`, `write`,
`flush`, and `close` callbacks. Each successful connection is closed once
before reconnecting or returning. Connector failures must clean up resources
created before a handle is returned. Source and destination remain caller-owned.

Connector and transport errors include a message and a WIT error kind:
`unexpected-eof`, `broken-pipe`, `connection-aborted`, `connection-reset`,
`connection-refused`, `not-connected`, `timed-out`, and `would-block` are
retryable; `fatal` is not. EOF on a connection also causes a retry. Source
and destination errors are never retried. Options specify the total number of
reconnects after the initial attempt and the delay in milliseconds. Errors
return an optional transfer error and a list of connection-close errors, so a
cleanup failure is reported even after a successful transfer.

All callbacks are synchronous and must not reenter the component. Authenticate
the same peer on every connection and set appropriate timeouts; checksums do
not encrypt or authenticate the transport. A failed transfer can leave partial
output. Acknowledgements mean written, not durable, and losing the final
acknowledgement leaves completion uncertain. Recovery state exists only for
the duration of the call.

## Runtime capabilities

The component performs filesystem operations through Rust's standard library.
Configure the server-side WASI runtime to preopen only the directories the
component needs; paths in requests are resolved within those granted
capabilities. Do not pass password-bearing requests to logs.

External archive extraction creates a temporary directory in the destination
or its nearest existing parent. That directory must be writable and accessible
through a WASI preopen.

## WIT interface

The streaming interface is defined in [`wit/world.wit`](./wit/world.wit); the
default JSON-only interface is in [`wit/legacy/world.wit`](./wit/legacy/world.wit):

```wit
execute: func(operation: string, request-json: string) -> result<string, string>;
```

For example, `check_archive` accepts the same JSON request as the native C
binding:

```json
{"archive":"backup.zar"}
```
