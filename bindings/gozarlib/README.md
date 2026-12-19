# gozarlib

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

For public functions, callback types, and streaming methods, see the
[Go API reference](./API.md).

JSON request password fields accept UTF-8 strings or arbitrary bytes. Use
`gozarlib.PasswordBytes{255, 0, 128}` for `password`, `new_password`, or
values in `passwords`; ordinary `[]byte` is encoded as base64 by Go's JSON
encoder. `RemoveCommitsOptions.PasswordBytes` and `PasswordsBytes` provide
byte passwords for selected-commit removal. Do not log password-bearing JSON.

`ExecuteWithCallbacks` and `ExecuteJSONWithCallbacks` accept `ArchiveCallbacks`
for progress, cooperative cancellation and overwrite confirmation. Callbacks
may run concurrently; errors and panics are returned to the caller. See the
[C callback contract](../czarlib/include/czarlib.h) for supported operations,
event meanings and partial-output caveats.

`InspectArchiveStream` supports bounded `list`, `metadata`, `extract`,
`commit_ids`, `resolve_name`, and `materialize`
on an `io.ReadSeeker`. Its options and limits match the C reader API; the
source must remain unchanged and its position is not preserved.
`InspectArchiveStreamWithCallbacks` supports progress and cancellation. Advance
events count bytes actually read, including repeated reads; cancellation is
cooperative at I/O boundaries. Overwrite callbacks are rejected.

`gozarlib` is the Go wrapper for the Rust `zarlib` archive library. It calls
the `czarlib` C ABI through cgo and provides both a generic JSON dispatcher
and Go functions for every C-wrapper operation:

- `CreateArchive`
- `AddArchive`
- `ExportArchive`
- `CreateOverlayArchive`, `SaveOverlayArchive`, `CombineArchives`
- `AddOverlay`, `RemoveOverlayEntries`, `ListArchiveWithOverlay`
- `ReadCustomMetadataWithOverlay`, `UpdateOverlayCustomMetadata`
- `RemoveArchive`
- `RenameArchiveEntries`
- `JoinArchive`
- `UndoArchive`
- `RemoveArchiveCommits`
- `EncryptArchiveCommits`
- `ChangeEncryptionForCommits`
- `DecryptArchiveCommits`
- `CheckArchive`
- `InfoArchive`
- `CrossCommitReferences`
- `ListArchive`
- `GrepArchive`
- `DiffArchive`
- `UpdateCommitDetails`
- `ExtractArchive`
- `ExtractArchiveToMemory`

The request fields, validation, response shapes, encryption and archive
semantics are shared with `czarlib`. See
[`czarlib/README.md`](../czarlib/README.md) for all request options, filter
formats, encryption scope, per-commit password behavior, and limitations. Create
and Add requests may include `.zip`, `.7z`, `.tar`, `.tar.gz`, or `.tgz` source
paths; their contents are imported into the resulting ZAR using the source
archive's internal paths.
Use `details: true` with `ListArchive` or `ListArchiveWithOverlay`, and
`include_blocks: true` with `InfoArchive`, for the shared inspection schema.

`DiffArchive` returns a `json.RawMessage` containing the category maps in the
[C diff schema](../czarlib/README.md), or an error.

`RemoveArchiveCommits(archive, commits, options)` removes selected commit IDs
and returns whether retained history was replay-validated. Set `options.Output`
to write a separate archive; otherwise the input is replaced. Password options
use the same UTF-8 string conventions as the C JSON API.

`RenameArchiveEntries(archive, renames, options)` moves a nonempty slice of
`ArchiveRename` pairs in one commit. `RenameOptions.Base` selects an overlay
base. `Password` is a byte slice used both for history and to encrypt the new
commit; `Passwords` maps commit IDs to history password bytes. A nil password
disables new-commit encryption, while a non-nil empty slice is an empty
password. `AEAD` and `EncryptionScope` select the new commit's encryption.

The Go wrapper provides `ReadCustomMetadata` and `UpdateCustomMetadata`.
Requests use the same JSON fields as the C API:

```go
response, err := gozarlib.UpdateCustomMetadata(map[string]any{
    "archive": "backup.zar",
    "set": map[string]any{"project": "example", "revision": 3},
})
if err != nil {
    return err
}
metadata, err := gozarlib.ReadCustomMetadata(map[string]any{
    "archive": "backup.zar",
})
if err != nil {
    return err
}
fmt.Println(string(metadata))
```

`ReadCustomMetadata` returns a JSON object in `json.RawMessage`.
`UpdateCustomMetadata` accepts `set` and/or `remove` and appends a
metadata-only commit. Values are strings, signed integers, or finite numbers;
updates require an unencrypted archive. See the
[`czarlib` guide](../czarlib/README.md) for the request schema.

## Requirements and build

Install Go with cgo enabled, a C compiler, and the Rust toolchain. Build the
native C ABI library from the repository root before running Go commands:

```sh
cargo build -p czarlib
cd bindings/gozarlib
go test ./...
```

The cgo configuration links `target/debug/libczarlib.so` on Linux and
`target/debug/libczarlib.dylib` on macOS, with a runtime search path pointing
to the repository's `target/debug` directory. For a release build, run
`cargo build --release -p czarlib`, then adjust the `-L` and rpath settings in
`gozarlib.go` to point to `target/release`.

The Go package currently uses the dynamically linked C ABI library; make sure
it remains available at runtime. cgo must not be disabled.

## Go API

Pass request values as Go maps or structs. The response is JSON and can be
decoded into application-specific types, or inspected as `json.RawMessage`.
Errors from request validation and archive operations are returned as Go
`error` values.

```go
response, err := gozarlib.CreateArchive(map[string]any{
    "archive": "backup.zar",
    "paths":   []string{"src", "README.md"},
    "block_size": 8 * 1024 * 1024,
})
if err != nil {
    return err
}
fmt.Println(string(response))
```

`ExecuteJSON(operation, requestJSON)` is also available for callers that
already have a JSON request. It rejects invalid JSON and non-object requests
before crossing the C boundary. `ExtractArchiveToMemory` returns a JSON object
whose values are byte arrays; decode it into `map[string][]byte`:

```go
response, err := gozarlib.ExtractArchiveToMemory(map[string]any{
    "archive": "backup.zar",
    "offset":  10,
    "size_limit": 4096,
})
if err != nil {
    return err
}
var files map[string][]byte
if err := json.Unmarshal(response, &files); err != nil {
    return err
}
```

Password fields in request values are plaintext credentials. Obtain them
securely, do not log password-bearing requests, and clear mutable credential
buffers when practical.

## Searching archive files

This example searches an existing `backup.zar`, including one line of context
before and after each match:

```go
package main

import (
    "encoding/json"
    "fmt"
    "log"

    "github.com/brmmm3/zar-rs/gozarlib"
)

func main() {
    response, err := gozarlib.GrepArchive(map[string]any{
        "archive": "backup.zar", "file_filter": "*.txt",
        "pattern": "(?i)TODO|FIXME", "before": 1, "after": 1,
    })
    if err != nil {
        log.Fatal(err)
    }
    var files []struct {
        Path string `json:"path"`
        Lines []struct {
            Number  uint64 `json:"line_number"`
            Bytes   []byte `json:"bytes"`
            IsMatch bool   `json:"is_match"`
        } `json:"lines"`
    }
    if err := json.Unmarshal(response, &files); err != nil {
        log.Fatal(err)
    }
    for _, file := range files {
        for _, line := range file.Lines {
            fmt.Printf("%s:%d match=%t bytes=%v\n", file.Path, line.Number, line.IsMatch, line.Bytes)
        }
    }
}
```

`GrepArchive` returns a `json.RawMessage` or an error. The result groups
one-based lines by archive path, omits files without matches, and retains line
contents as bytes (without the line terminator), including non-UTF-8 data.
`is_match` distinguishes matches from context. See the
[grep contract](../czarlib/README.md#searching-archive-files) for glob,
regex, commit, encryption, integrity, and memory behavior.

## Streaming

`CreateArchiveFromReaders` creates an archive directly from `io.Reader` values.
The destination must be an empty `io.WriteSeeker`, opened for writing and
seeking (not append mode). `ExtractSingleFileToWriter` reads from an
`io.ReadSeeker` and writes one member to any `io.Writer`:

```go
err := gozarlib.CreateArchiveFromReaders(archive, []gozarlib.StreamInput{
    {Path: "hello.txt", Reader: strings.NewReader("hello")},
}, map[string]any{
    "encoding_options": map[string]any{"block_size": 65536, "compression_level": 3},
})
if err != nil {
    return err
}
n, err := gozarlib.ExtractSingleFileToWriter(archive, "hello.txt", destination, nil)
```

For creation, options can include `encoding_options`, `password`, `aead`, and
`encryption_scope`; extraction accepts `password`, `passwords`, and `to`.
`directories`, `entries`, and `entry_metadata` follow the
[C streaming schema](../czarlib/README.md#streaming). Pass `nil` for defaults.
Paths are archive-relative. See
the [`czarlib` guide](../czarlib/README.md) for encryption and commit options.
Inputs are consumed synchronously, and callers own and must close or flush
their streams. Errors may leave partial output: the extraction count reports
bytes accepted by the writer even on failure. Callback errors remain available
via `errors.Is`; callback panics become errors. Separate calls can run
concurrently when their streams are safe to use independently.

`NewCompressedStream` wraps an `io.Reader` and/or `io.Writer` for compressed,
checksummed transport. Its `Write` implements `io.Writer`, and `Read` reports
`io.EOF` at the end of the transport. `Flush` emits buffered blocks and calls
the writer's `Flush() error` method if it has one; otherwise it only emits
the blocks. `Close` releases native resources without flushing or closing the
underlying transport. Always close the wrapper, do not copy it, and do not
reenter it from its callbacks.

`LastWrittenBlock`, `LastReadBlock`, and `NextWriteBlock` expose checkpoints.
`CompressedStreamOptions` supports legacy mode or resuming identified streams;
resume requires caller-coordinated acknowledgements and identical replay.
The transport provides integrity checks, not authentication or encryption.
See the [streaming guide](../../doc/streaming.md) for recovery details.

### Automatic recovery

`SendRecoverableStream(source, connector, options)` and
`ReceiveRecoverableStream(destination, connector, options)` transfer bytes
using the separate `ZARREC01` protocol, not `CompressedStream`. A
`RecoveryConnector` returns a fresh `io.ReadWriteCloser` for the same
authenticated peer on each call and must set appropriate I/O timeouts. Its
connections are closed before reconnecting or returning. Close errors are
returned even if the transfer otherwise succeeds. Source and destination
remain caller-owned; the destination is not flushed.

Nil options use three reconnects and a 100 ms delay. Non-nil
`StreamRecoveryOptions` specifies the total `MaxReconnects` and a nonnegative,
whole-millisecond `ReconnectDelay`; zero retries disables reconnection.
Connection resets, broken pipes, refused or aborted connections, timeouts,
would-block, and unexpected EOF are retryable. Callback errors remain
available through `errors.Is`, and callback panics become errors.

Acknowledgements confirm writes, not durability; a lost final acknowledgement
can leave completion uncertain. Errors can leave partial output. Recovery
state is in memory only, and the protocol supplies neither encryption nor
authentication. See the [streaming guide](../../doc/streaming.md#library-apis).

## Examples

The direct API example creates an archive, lists and checks it, extracts
contents to memory, and displays archive information:

```sh
go run ./examples/basic backup.zar ./README.md
```

The streaming example creates a seekable archive and extracts one member:

```sh
go run ./examples/stream
```

The `zarc`-style example supports the C example's commands and aliases, plus
`memory` for in-memory extraction:

```sh
go run ./examples/zarc create backup.zar src/ README.md
go run ./examples/zarc add backup.zar config.toml
go run ./examples/zarc list backup.zar
go run ./examples/zarc info backup.zar
go run ./examples/zarc check backup.zar
go run ./examples/zarc extract backup.zar restored
go run ./examples/zarc memory backup.zar
go run ./examples/zarc remove backup.zar obsolete.txt
go run ./examples/zarc join backup.zar --from 00000001 --to 00000002
go run ./examples/zarc undo backup.zar 1
```

The tests cover archive operations, custom metadata, filters, extraction policies, memory
offset/size limits, both supported AEAD algorithms, per-commit passwords,
validation and failure cases, and concurrent calls.
