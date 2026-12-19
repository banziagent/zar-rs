# jzarlib-ffm Java API reference

`org.zar.jarlib.ffm.ZarLibrary` is the Java 25+ Foreign Function & Memory API
wrapper for `czarlib`. See the [package README](./README.md) for native library
loading and build instructions, and the [C API reference](../czarlib/API.md)
for complete operation request and response schemas.

## JSON operations

```java
String response = ZarLibrary.executeJson(
    "list_archive", "{\"archive\":\"backup.zar\"}");
```

The generic `executeJson(operation, requestJson)` method accepts any C JSON
operation. Operation-specific static methods cover create, add, export,
remove, rename, overlay operations, custom metadata, join, undo, commit removal,
encryption transforms, check, info, cross-commit references, list, diff,
commit details, grep, filesystem extraction, and in-memory extraction. Calls
return the JSON response string or throw `ZarException`.

`executeJson(operation, requestJson, ArchiveCallbacks)` adds optional progress,
cancellation, and overwrite callbacks. Native callbacks may run concurrently;
make callback state thread-safe. Callback failures are reported as the cause
of `ZarException`. Bounded-reader calls support progress/cancellation but not
overwrite confirmation.

`removeArchiveCommits` returns whether retained headers were replay-validated.
`renameArchiveEntries` accepts `ArchiveRename` values and optional overlay and
encryption parameters. Those typed methods accept password `byte[]` values;
the generic JSON API accepts UTF-8 strings or arrays of unsigned byte values.
Keep request JSON private because it may contain plaintext passwords.

## Streaming and transport

- `createArchiveFromReaders(SeekableByteChannel, List<StreamInput>, optionsJson)`
  creates from caller-owned `InputStream`s in an empty seekable channel.
- `extractSingleFileToWriter(channel, path, OutputStream, optionsJson)` streams
  one file and returns its byte count.
- `inspectArchiveStream(channel, operation, optionsJson[, callbacks])` performs
  bounded reader operations on an unchanged archive.
- `ZarLibrary.CompressedStream` exposes reads, writes, `flush`, stream views,
  and `StreamBlockId` resume checkpoints.
- `sendRecoverableStream` and `receiveRecoverableStream` use
  `RecoveryConnector`, `RecoveryConnection`, and `StreamRecoveryOptions`.

The calls are synchronous. Channels and streams remain caller-owned and are
not closed by ordinary archive operations. Creation requires an empty,
readable/writable seekable channel; an operation failure may leave partial
output. Compressed transport and the `ZARREC01` recoverable protocol are
distinct; neither provides transport encryption or peer authentication. See
the [README streaming section](./README.md#streaming) and
[streaming guide](../../doc/streaming.md).
