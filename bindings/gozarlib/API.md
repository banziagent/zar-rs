# gozarlib Go API reference

`gozarlib` is a cgo wrapper over `czarlib`. This page indexes the Go API; the
[package README](./README.md) provides setup and runnable examples, while the
[C API reference](../czarlib/API.md) defines operation request fields and JSON
response schemas.

## JSON operation functions

```go
func ExecuteJSON(operation string, requestJSON []byte) (json.RawMessage, error)
func ExecuteJSONWithCallbacks(operation string, requestJSON []byte,
    callbacks ArchiveCallbacks) (json.RawMessage, error)
func ExecuteWithCallbacks(operation string, request any,
    callbacks ArchiveCallbacks) (json.RawMessage, error)
```

`ExecuteJSON` accepts a UTF-8 JSON object and validates it before crossing the
C boundary. Named helpers accept Go request values and return the same JSON
response as `json.RawMessage`: `CreateArchive`, `AddArchive`, `ExportArchive`,
`RemoveArchive`, `RenameArchiveEntries`, `JoinArchive`, `UndoArchive`,
`RemoveArchiveCommits`, `EncryptArchiveCommits`,
`ChangeEncryptionForCommits`, `DecryptArchiveCommits`, `CheckArchive`,
`InfoArchive`, `CrossCommitReferences`, `ListArchive`, `DiffArchive`,
`GrepArchive`, `ExtractArchive`, `ExtractArchiveToMemory`,
`ReadCustomMetadata`, `UpdateCustomMetadata`, and the overlay helpers
`CreateOverlayArchive`, `SaveOverlayArchive`, `CombineArchives`, `AddOverlay`,
`RemoveOverlayEntries`, `ListArchiveWithOverlay`,
`ReadCustomMetadataWithOverlay`, and `UpdateOverlayCustomMetadata`.

Request and archive failures are returned as Go `error` values. JSON response
bytes can be decoded into application-specific types. Use `PasswordBytes` for
arbitrary password bytes in generic JSON requests: Go serializes a plain `[]byte`
as base64, whereas the C JSON password schema expects an integer array.

`ArchiveCallbacks` has optional `OnProgress`, `IsCancelled`, and
`ConfirmOverwrite` functions. Callbacks may execute concurrently; errors and
panics are returned to the caller. Progress event constants and overwrite
decisions are `ProgressEvent` and `OverwriteDecision`.

## Typed helpers

- `RenameArchiveEntries(archive, renames, options)` accepts `[]ArchiveRename`
  and `RenameOptions`. A nil password disables encryption; a non-nil empty
  slice is an empty password.
- `RemoveArchiveCommits(archive, commits, options)` returns
  `(replayValidated, error)`. `RemoveCommitsOptions` supports string or byte
  passwords and an optional output path.

## Streaming APIs

- `CreateArchiveFromReaders(dst io.WriteSeeker, inputs []StreamInput,
  options any) error`
- `ExtractSingleFileToWriter(archive io.ReadSeeker, path string, dst io.Writer,
  options any) (uint64, error)`
- `InspectArchiveStream(archive io.ReadSeeker, operation string, options any)`
  and `InspectArchiveStreamWithCallbacks`
- `NewCompressedStream(reader io.Reader, writer io.Writer,
  options CompressedStreamOptions)` returns an `io.Reader`/`io.Writer`-style
  wrapper with `Flush`, checkpoint accessors, and `Close`.
- `SendRecoverableStream` and `ReceiveRecoverableStream` use a fresh
  `RecoveryConnector` connection per attempt and optional
  `StreamRecoveryOptions`.

Archive streams must be seekable where required; callers own and close/flush
them. Failures can leave partial output. Compressed transport is distinct from
recoverable transport and provides neither encryption nor peer authentication.
See the [README streaming section](./README.md#streaming) and
[streaming guide](../../doc/streaming.md) for contracts.
