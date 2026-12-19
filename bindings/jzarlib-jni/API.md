# jzarlib-jni Java API reference

`org.zar.jarlib.jni.ZarLibrary` is a JNI wrapper for `czarlib`. This page
summarizes the Java entry points; see the [package README](./README.md) for
native build/loading instructions and runnable examples, and the
[C API reference](../czarlib/API.md) for the shared operation schemas.

## JSON archive operations

```java
String response = ZarLibrary.executeJson(
    "list_archive", "{\"archive\":\"backup.zar\"}");
```

`executeJson(operation, requestJson)` dispatches any supported operation and
returns a JSON response string. Operation-specific static methods are also
available for create, add, export, remove, rename, overlay operations, custom
metadata, join, undo, commit removal, encryption transforms, check, info,
cross-commit references, list, diff, commit details, grep, extraction, and
in-memory extraction. Their request fields and result schemas are those of
`czarlib`.

Request or archive failures throw `ZarException`. JSON password values are
UTF-8 strings or arrays of unsigned byte values; Java's signed `byte` values
must be converted with `Byte.toUnsignedInt` when encoded as JSON. Typed rename
and commit-removal methods accept byte arrays directly. Password arrays are
caller-owned secrets; clear them when practical and never log request JSON.

`removeArchiveCommits(Path archive, List&lt;String&gt; commits, Path output,
byte[] password, Map&lt;String, byte[]&gt; passwords)` returns whether retained
headers were replay-validated. `renameArchiveEntries` accepts
`ArchiveRename(from, to)` values and optional overlay, password, AEAD, and
scope parameters.

## Callbacks

`executeJson(operation, requestJson, ArchiveCallbacks)` accepts optional
`ProgressCallback`, `CancellationCallback`, and `OverwriteCallback` values.
`ProgressEvent` identifies progress events, and `OverwriteDecision` represents
the four supported decisions. Native callbacks may run concurrently on worker
threads, so callback state must be thread-safe. Callback exceptions are
reported as the cause of `ZarException`. Cancellation is cooperative and does
not roll back partial output. Bounded reader calls do not support overwrite
callbacks.

## Streaming and transport

- `createArchiveFromReaders(SeekableByteChannel, List<StreamInput>, optionsJson)`
  writes named `InputStream` content into an empty, readable/writable,
  seekable archive.
- `extractSingleFileToWriter(SeekableByteChannel, path, OutputStream, optionsJson)`
  streams one regular file and returns the byte count.
- `inspectArchiveStream(channel, operation, optionsJson[, callbacks])` runs
  bounded reader operations without materializing the archive.
- `ZarLibrary.CompressedStream` wraps caller-owned streams, exposes
  `StreamBlockId` checkpoints, and requires explicit `flush` before close when
  writing.
- `sendRecoverableStream` and `receiveRecoverableStream` use a fresh
  `RecoveryConnection` supplied by `RecoveryConnector` and optional
  `StreamRecoveryOptions`.

Calls are synchronous. The archive channel must be seekable and start at zero;
the caller owns and closes all inputs, channels, and outputs. Failures may leave
partial output. Compressed and recoverable transports use separate protocols;
neither authenticates peers nor encrypts transport data. See the
[streaming section](./README.md#streaming) and
[streaming guide](../../doc/streaming.md) for precise contracts.
