# csharpzarlib C# API reference

`ZarLibrary` is a .NET wrapper over the `czarlib` C ABI. This is a concise
reference to managed entry points; see the [package README](./README.md) for
installation, native-library setup, and examples, and the
[C API reference](../czarlib/API.md) for JSON schemas.

## Archive operations

Generic calls accept either a JSON string or a serializable request object and
return a JSON response string:

```csharp
string response = ZarLibrary.Execute("list_archive", new { archive = "backup.zar" });
string response = ZarLibrary.ExecuteJson("list_archive", "{\"archive\":\"backup.zar\"}");
```

`Execute` and `ExecuteJson` dispatch any supported operation. Named helpers
include `CreateArchive`, `AddArchive`, `ExportArchive`, `RemoveArchive`,
`RenameArchiveEntries`, `JoinArchive`, `UndoArchive`, `RemoveArchiveCommits`,
`EncryptArchiveCommits`, `ChangeEncryptionForCommits`,
`DecryptArchiveCommits`, `CheckArchive`, `InfoArchive`,
`CrossCommitReferences`, `ListArchive`, `DiffArchive`, `UpdateCommitDetails`,
`GrepArchive`, `ExtractArchive`, `ExtractArchiveToMemory`,
`ReadCustomMetadata`, `UpdateCustomMetadata`, and the overlay helpers
`CreateOverlayArchive`, `SaveOverlayArchive`, `CombineArchives`, `AddOverlay`,
`RemoveOverlayEntries`, `ListArchiveWithOverlay`,
`ReadCustomMetadataWithOverlay`, and `UpdateOverlayCustomMetadata`.

Responses remain JSON strings except `ReadCustomMetadata`, which returns
`Dictionary<string, JsonElement>`, `ExtractArchiveToMemory`, which returns
`Dictionary<string, byte[]>`, and typed removal helpers, which return whether
retained history was replay-validated. Failures throw `ZarException`; its
`Status` is `1` for request/archive errors, `2` for invalid native arguments or
allocation, `3` for a caught Rust panic, and `0` for wrapper validation errors.

For arbitrary password bytes, use `ZarLibrary.PasswordBytes(ReadOnlySpan<byte>)`
in JSON request objects. `RenameArchiveEntries` and
`RemoveArchiveCommitsBytes` accept byte arrays directly. Protect and clear
password buffers, and never log password-bearing JSON.

## Callbacks

`ArchiveCallbacks` supports optional `OnProgress`, `IsCancelled`, and
`ConfirmOverwrite` delegates. `ProgressEvent` names progress event kinds;
`OverwriteDecision` represents `Yes`, `No`, `Always`, or `Never`. Callbacks can
run concurrently on native worker threads. Their exceptions propagate after
the native call; cancellation is cooperative and does not roll back changes.

## Streaming

- `CreateArchiveFromReaders(Stream archive, IEnumerable&lt;ZarStreamInput&gt; inputs,
  object? options = null)` writes to an empty, seekable archive.
- `ExtractSingleFileToWriter(Stream archive, string path, Stream destination,
  object? options = null)` returns the number of bytes written.
- `InspectArchiveStream` performs bounded operations on a readable, seekable
  archive and optionally accepts `ArchiveCallbacks`.
- `ZarCompressedStream` adapts a caller-owned stream, exposing `Flush` and
  `ZarStreamBlockId` checkpoints.
- `SendRecoverableStream` and `ReceiveRecoverableStream` use a
  `Func<Stream>` connector and optional `ZarStreamRecoveryOptions`.

Callers own all ordinary input/output streams. Compressed wrapper disposal does
not flush or close the underlying transport. Recoverable connections are owned
by the transfer and disposed on reconnect/completion. These transport APIs are
not interchangeable; see the [README](./README.md#streaming) and
[streaming guide](../../doc/streaming.md).
