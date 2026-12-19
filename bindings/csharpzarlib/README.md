# csharpzarlib

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

For public methods, callbacks, and streaming types, see the
[C# API reference](./API.md).

`ZarLibrary.InspectArchiveStream` supports bounded `list`, `metadata`, `extract`,
`commit_ids`, `resolve_name`, and `materialize` on a readable, seekable stream.
Its options and limits match the C
reader API; the source must remain unchanged and its position is not preserved.
The `ArchiveCallbacks` overload reports bytes actually read, including repeated
reads, and supports cancellation at I/O boundaries. Overwrite callbacks are
rejected.

`ZarLibrary.Execute` and `ExecuteJson` accept an `ArchiveCallbacks` argument
for progress, cooperative cancellation and interactive overwrite decisions.
Callbacks may run concurrently on worker threads; their exceptions propagate.
For events, operation support and partial-output caveats, see the
[C callback contract](../czarlib/include/czarlib.h).

C# (.NET 10) wrapper for ZAR. It P/Invokes the `czarlib` JSON C ABI and exposes
archive operations for create, add, export, remove, custom metadata, join, undo,
encrypt/decrypt commit ranges, check, info, list, grep, extract and in-memory extract.
Request and response fields are documented in
[../czarlib/README.md](../czarlib/README.md).
Overlay JSON methods are `CreateOverlayArchive`, `SaveOverlayArchive`,
`CombineArchives`, `AddOverlay`, `RemoveOverlayEntries`,
`ListArchiveWithOverlay`, `ReadCustomMetadataWithOverlay`, and
`UpdateOverlayCustomMetadata`; they use the shared C request schemas.
`ChangeEncryptionForCommits` re-encrypts only encrypted commits; `RemoveArchive`
and `JoinArchive` accept the encryption fields in those same schemas.
`ListArchive` and `ListArchiveWithOverlay` accept `details = true`; `InfoArchive`
accepts `include_blocks = true` for the shared detailed inspection schema.
Create and Add requests may include `.zip`, `.7z`, `.tar`, `.tar.gz`, or `.tgz`
source paths; their contents are imported into the resulting ZAR using the
source archive's internal paths.

`ZarLibrary.CrossCommitReferences(request)` returns the shared JSON reference
inventory. `InfoArchive` reports per-commit cross-reference counts.
`GrepArchive(request)` returns grep results as JSON using the C schema.
`DiffArchive(request)` returns commit differences as JSON using the
[C diff schema](../czarlib/README.md).
`UpdateCommitDetails(request)` changes or removes commit name and description
using the [C request schema](../czarlib/README.md).
`RemoveArchiveCommits(archive, commits, output, password, passwords)` removes
selected commits and returns whether retained history was replay-validated.
The optional output path leaves the input unchanged; this overload uses strings.
`RemoveArchiveCommitsBytes` accepts arbitrary default and per-commit byte passwords.

Generic JSON requests accept byte passwords through `ZarLibrary.PasswordBytes(bytes)`
for `password`, `new_password`, and values in `passwords`. The helper produces
integer arrays; ordinary `byte[]` is serialized as base64 by `System.Text.Json`.
Password-bearing requests contain plaintext credentials and must not be logged.

`RenameArchiveEntries(archive, renames, baseArchive, password, passwords, aead,
encryptionScope)` moves archive-relative `(From, To)` pairs in one commit.
`baseArchive` selects an overlay base. `password` is an arbitrary byte array
used to unlock history and encrypt the new commit; `passwords` maps commit IDs
to byte arrays for history. A null password disables new-commit encryption,
while an empty array is an empty password. Callers retain and must clear their
password arrays.

The C# wrapper provides `ReadCustomMetadata` and `UpdateCustomMetadata`:

```csharp
ZarLibrary.UpdateCustomMetadata(new
{
    archive = "backup.zar",
    set = new Dictionary<string, object>
    {
        ["project"] = "example",
        ["revision"] = 3,
    },
});
var metadata = ZarLibrary.ReadCustomMetadata(new { archive = "backup.zar" });
```

`ReadCustomMetadata` returns a dictionary of `JsonElement` values.
`UpdateCustomMetadata` accepts a `set` object and/or `remove` array and appends
a commit without file changes. Values are strings, signed integers, or finite
numbers; updates require an unencrypted archive. See the
[`czarlib` guide](../czarlib/README.md) for the request schema.

## NuGet and native library

The default `ZarLib` NuGet package contains the managed wrapper only. Install
or build a compatible `czarlib` shared library separately for the application's
operating system and architecture. Its filename must be `czarlib.dll` on
Windows, `libczarlib.so` on Linux, or `libczarlib.dylib` on macOS. Put it in
the application directory or set `ZAR_LIBRARY` to its absolute path. Otherwise
native calls fail with a library-loading error.

The release workflow also builds the `ZarLib.x64` and `ZarLib.arm64` packages
with native binaries for `win-x64` and `win-arm64`, respectively. Packages
built with `NativeLibraryPath` include only the library for the specified
`RuntimeIdentifier`; other runtimes still need their own compatible library.
The manually triggered **Build and upload Windows NuGet packages** workflow
rebuilds these packages from the selected workflow branch or tag and uploads
them to an existing release whose version matches the project. Existing release
assets are replaced only when explicitly requested. GitHub release uploads do
not replace an already published NuGet.org package version.

To publish the managed `ZarLib` package to NuGet.org, run the manually triggered
**Publish ZarLib to NuGet** workflow with an existing release tag matching the
project version. Configure the repository Actions secret `NUGET_API_KEY` with a
NuGet.org API key that has push permission. NuGet.org does not allow overwriting
an already published package version.
For example, to bundle a locally built Linux x64 library:

```sh
cargo build --release -p czarlib
dotnet pack bindings/csharpzarlib/ZarLib/ZarLib.csproj -c Release \
  -p:RuntimeIdentifier=linux-x64 \
  -p:NativeLibraryPath="$PWD/target/release/libczarlib.so"
```

Build the native library for the selected runtime and architecture before
packing; the packaging process does not cross-compile or verify its architecture.

## Build the native library

```sh
cargo build -p czarlib          # target/debug/libczarlib.so
```

The library is located via `ZAR_LIBRARY` (full path), the application directory,
or `target/{debug,release}` in any parent directory of the working or
application directory.

## Streaming

The streaming methods use .NET streams directly, without buffering entire files
or archives in the wrapper. They require a `czarlib` build with the streaming ABI.
Creation options support `directories`, `entries`, and `entry_metadata` using
the [C streaming schema](../czarlib/README.md#streaming).

```csharp
using Zar;

using var source = File.OpenRead("photo.bin");
using var archive = new MemoryStream();
ZarLibrary.CreateArchiveFromReaders(archive, [new ZarStreamInput("photos/é.bin", source)],
    new { encoding_options = new { block_size = 65536 }, password = "secret" });

archive.Position = 0;
using var output = File.Create("restored.bin");
ulong written = ZarLibrary.ExtractSingleFileToWriter(archive, "photos/é.bin", output,
    new { password = "secret" });
```

Creation reads each source from its current position; the archive destination
must be empty, writable, seekable, and support writes at seeked positions (not
append-only). Extraction requires a readable, seekable archive and a writable
destination; the destination need not be seekable. Paths are UTF-8 archive paths.
Streams remain open; callers own flushing and disposal. Errors can leave partial
output. Exceptions from streams are rethrown, while native errors are `ZarException`.

The optional options argument accepts a JSON string or serializable object.
Creation supports `encoding_options` (including `block_size` and
`compression_level`), `password`, `aead`, and `encryption_scope`; extraction
supports `password`, per-commit `passwords`, and `to`. See the C wrapper's
documentation for their values.

`ZarCompressedStream` wraps a caller-owned `Stream` as a compressed,
checksummed transport. `Flush()` emits buffered blocks and flushes the
underlying stream; disposal releases the wrapper without flushing or closing
the transport. `LastWrittenBlock`, `LastReadBlock`, and `NextWriteBlock`
expose optional `ZarStreamBlockId` checkpoints. Constructor checkpoints resume
identified streams; legacy mode has no IDs. Resume requires caller-coordinated
acknowledgements and identical replay. Calls on a wrapper are serialized, but
its callbacks must not reenter it. Checksums do not authenticate or encrypt
data; see the [streaming guide](../../doc/streaming.md) for recovery details.

### Automatic recovery

`ZarLibrary.SendRecoverableStream(source, connector, options)` and
`ReceiveRecoverableStream(destination, connector, options)` transfer bytes
using the separate `ZARREC01` protocol, not `ZarCompressedStream`. The
`Func<Stream>` connector returns a fresh readable, writable stream for the
same authenticated peer each time and must configure I/O timeouts. Each
connection is disposed before reconnecting or returning. Source and
destination remain caller-owned; the destination is not flushed.

`ZarStreamRecoveryOptions` defaults to three reconnects and a 100 ms delay;
zero reconnects disables retries. The delay must be a nonnegative whole
number of milliseconds. Retryable socket exceptions include connection
reset, aborted or refused, not connected, timeout and would-block; wrapped
`SocketException`, `TimeoutException`, and `EndOfStreamException` are
recognized. Other exceptions fail the transfer. Callback exceptions are
re-thrown; when connection disposal fails, an `AggregateException` contains
the transfer failure, if any, and all recorded disposal failures.

Acknowledgements confirm writes, not durability; a lost final acknowledgement
can leave completion uncertain. Errors can leave partial output. Recovery
state is in memory only, and the protocol supplies neither encryption nor
authentication. See the [streaming guide](../../doc/streaming.md#library-apis).

## API

```csharp
using Zar;

ZarLibrary.CreateArchive(new { archive = "a.zar", paths = new[] { "input" }, password = "secret" });
string listing = ZarLibrary.ListArchive(new { archive = "a.zar", password = "secret" });
Dictionary<string, byte[]> files = ZarLibrary.ExtractArchiveToMemory(new { archive = "a.zar", password = "secret" });
```

- Requests are JSON strings or any object serializable to a JSON object (null
  properties are omitted). Responses are JSON strings.
- `ZarLibrary.Execute(operation, request)` and `ExecuteJson(operation, json)`
  call any operation directly. `ReadCustomMetadata` returns a typed map of
  `JsonElement` values; `UpdateCustomMetadata` takes `set` and/or `remove`
  fields in its request object.
- Failures throw `ZarException` (`Status`: 1 request/archive error, 2 invalid
  pointer/allocation, 3 Rust panic, 0 wrapper-side validation).
- Calls are thread-safe. Encryption options (`password`, `passwords` per commit
  ID, `aead`, `encryption_scope`) behave as in the C wrapper.
- `EncryptArchiveCommits` uses `new_password` for transformed commits and
  `password`/`passwords` to unlock already-encrypted commits.
  `DecryptArchiveCommits` uses the latter fields to unlock commits being
  decrypted. Transformations also inspect commits outside the selected range
  for cross-commit references. When commits use different passwords, supply
  their current passwords through the per-commit `passwords` map instead of
  a single default `password`.

## Searching archive files

Search an existing `backup.zar`, including one line of context on each side:

```csharp
using System;
using System.Text.Json;
using Zar;

string response = ZarLibrary.GrepArchive(new
{
    archive = "backup.zar",
    file_filter = "*.txt",
    pattern = "(?i)TODO|FIXME",
    before = 1,
    after = 1,
});
using var results = JsonDocument.Parse(response);
foreach (var file in results.RootElement.EnumerateArray())
{
    foreach (var line in file.GetProperty("lines").EnumerateArray())
    {
        Console.WriteLine($"{file.GetProperty("path").GetString()}:" +
            $"{line.GetProperty("line_number").GetInt64()} " +
            $"match={line.GetProperty("is_match").GetBoolean()} " +
            $"bytes={line.GetProperty("bytes").GetRawText()}");
    }
}
```

`GrepArchive` returns JSON and throws `ZarException` on request or archive
errors. Results are grouped by path and exclude files without matches.
`line_number` is one-based, `is_match` identifies matches versus context,
and `bytes` is an array of raw byte values without the line terminator; it
need not be UTF-8. See the
[grep contract](../czarlib/README.md#searching-archive-files) for glob,
regex, commit, encryption, integrity, and memory behavior.

## Tests and examples

```sh
cd ZarLib.Tests && dotnet test     # encrypted tests take about a minute in debug builds
cd examples/Basic && dotnet run
cd examples/Streaming && dotnet run
cd examples/Zarc && dotnet run -- c demo.zar somedir
cd examples/Zarc && dotnet run -- l demo.zar
```

The `Zarc` example supports `create|c`, `add|a`, `remove|r`, `join|j`,
`check|k`, `info|i`, `list|l`, `extract|e` (`--dry-run`) and `memory`.
