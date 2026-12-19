# jzarlib-ffm

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

For public Java methods, callbacks, and streaming types, see the
[FFM Java API reference](./API.md).

JSON operations accept passwords as UTF-8 strings or arrays of unsigned byte
integers for `password`, `new_password`, and `passwords` values. Convert Java
signed bytes with `Byte.toUnsignedInt` when constructing JSON. See the
[C JSON password contract](../czarlib/README.md#c-abi-and-error-handling).

`inspectArchiveStream` supports bounded `list`, `metadata`, `extract`,
`commit_ids`, `resolve_name`, and `materialize` on
a seekable channel using the C reader API's JSON options and limits. The source
must remain unchanged, and the channel position is not preserved.
The `ArchiveCallbacks` overload reports actual bytes read, including repeated
reads, and supports cooperative cancellation at I/O boundaries. Overwrite
callbacks are rejected.

Overlay methods `createOverlayArchive`, `saveOverlayArchive`, `combineArchives`,
`addOverlay`, `removeOverlayEntries`, `listArchiveWithOverlay`,
`readCustomMetadataWithOverlay`, and `updateOverlayCustomMetadata` take JSON
requests using the [C schemas](../czarlib/README.md).
`changeEncryptionForCommits` uses the same JSON fields as
`encryptArchiveCommits`, but changes only already-encrypted commits.
List requests accept `"details":true` and info requests accept
`"include_blocks":true`; see the [C inspection schema](../czarlib/README.md).

`ZarLibrary.removeArchiveCommits(archive, commits, output, password, passwords)`
removes selected commit IDs and returns whether retained history was replayed.
`output` and the default password may be null; passwords are byte arrays and
may contain arbitrary bytes. Callers must clear their own password arrays.

`ZarLibrary.renameArchiveEntries(archive, renames, base, password, passwords,
aead, encryptionScope)` moves `ArchiveRename(from, to)` paths in one commit.
`base` selects an overlay base. A non-null byte-array `password` unlocks history
and encrypts the new commit; `passwords` supplies per-commit history passwords.
Null algorithm or scope selects the default. Callers must clear their arrays.

`jzarlib-ffm` is the Java Foreign Function & Memory API binding to `czarlib`. It
requires Java 25 or newer and exposes the JSON operations for create, add,
export, remove, custom metadata, join, undo, encrypt/decrypt commit ranges, check, info,
list, grep, filesystem extract, and in-memory extract. See
[`czarlib/README.md`](../czarlib/README.md) for all request fields, filters,
encryption settings, and support boundaries. Create and Add requests may include
`.zip`, `.7z`, `.tar`, `.tar.gz`, or `.tgz` source paths; their contents are
imported into the resulting ZAR using the source archive's internal paths.

`ZarLibrary.crossCommitReferences(requestJson)` returns the shared JSON
reference inventory, and `infoArchive` reports per-commit reference counts.
`ZarLibrary.grepArchive(requestJson)` searches files using the C JSON schema.
`ZarLibrary.diffArchive(requestJson)` returns commit differences using the
[C diff schema](../czarlib/README.md).
`ZarLibrary.updateCommitDetails(requestJson)` edits commit details using the
[C request schema](../czarlib/README.md).

The FFM wrapper provides `readCustomMetadata` and `updateCustomMetadata` for
archive-level custom key/value metadata. Reading returns the effective values
as a JSON object; updating accepts a `set` object and/or `remove` array and
appends a commit without file changes. Values are strings, signed integers,
or finite numbers, and updates require an unencrypted archive. This is
separate from per-file permissions and timestamps; see the
[`czarlib` guide](../czarlib/README.md) for the request schema.

## Build and test

Build the C ABI shared library, then run the Java tests:

```sh
cargo build --release -p czarlib
cd bindings/jzarlib-ffm
mvn test
```

By default the Java binding loads `../../target/release/libczarlib.so` on Linux
(or the platform-specific name) relative to the module working directory.
Override it with `-Dzar.library=/absolute/path/to/libczarlib.so`. The test
runtime enables native access for the FFM API.

## Publishing to GitHub Packages

The `Publish jzarlib to GitHub Packages` workflow publishes both Java bindings.
Run it from the GitHub Actions tab with a stable release tag matching the
versions in both Maven POM files. The workflow builds the native library and
deploys the artifacts using the repository-scoped `GITHUB_TOKEN`.

## Publishing to Maven Central

The Maven coordinates are `io.github.brmmm3:jzarlib-ffm`. Configure a GPG
signing key, publish its public key, and obtain a
[Central Portal user token](https://central.sonatype.org/publish/generate-portal-token/).
`gh auth login` does not provide these credentials to Maven. Configure the
token username and password in Maven's user `settings.xml` under server ID
`central`; for example, using environment variables:

```xml
<settings>
  <servers>
    <server>
      <id>central</id>
      <username>${env.CENTRAL_TOKEN_USERNAME}</username>
      <password>${env.CENTRAL_TOKEN_PASSWORD}</password>
    </server>
  </servers>
</settings>
```

To publish both Java artifacts from GitHub Actions, run the
`Publish jzarlib to Sonatype` workflow with a stable release tag matching both
POM versions. Configure these repository Actions secrets:
`CENTRAL_TOKEN_USERNAME`, `CENTRAL_TOKEN_PASSWORD`, `GPG_PRIVATE_KEY` (ASCII
armored private key matching the configured signing-key fingerprint), and
`GPG_PASSPHRASE`.

Set those variables securely, then run from the repository root:

```sh
cargo build --release -p czarlib
cd bindings/jzarlib-ffm
mvn -Pcentral deploy
```

The `central` profile builds and signs the artifacts, uploads a bundle, and
waits for validation. Publish the validated deployment in the Central Portal.

To create a bundle without uploading it, run
`mvn -Pcentral deploy -DskipUpload=true` instead, then upload
`target/central-publishing/central-bundle.zip` manually. See
[Sonatype's publishing requirements](https://central.sonatype.org/publish/requirements/).
The normal `mvn deploy` without the profile still targets GitHub Packages and
requires separate Maven credentials for server ID `github`.

The JAR does not include `czarlib`; consumers must provide the native library
for their platform and set `-Dzar.library` as described above.

## Streaming

The streaming methods require a `czarlib` built with the streaming C ABI.
They process data incrementally: entry contents come from `InputStream`s and
one extracted entry is written to an `OutputStream`. The archive itself uses
a `SeekableByteChannel` because ZAR needs random access. Creation requires an
empty channel positioned at zero, opened for reading and writing; extraction
requires a readable, seekable channel.
Creation supports `directories`, `entries`, and `entry_metadata` through its
JSON options, using the [C streaming schema](../czarlib/README.md#streaming).

```java
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.List;
import org.zar.jarlib.ffm.ZarLibrary;

try (var archive = Files.newByteChannel(Path.of("backup.zar"),
        StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING,
        StandardOpenOption.READ, StandardOpenOption.WRITE);
     var input = Files.newInputStream(Path.of("source.bin"));
     var output = Files.newOutputStream(Path.of("restored.bin"))) {
    ZarLibrary.createArchiveFromReaders(archive,
        List.of(new ZarLibrary.StreamInput("source.bin", input)),
        "{\"encoding_options\":{\"block_size\":65536}}");
    long bytes = ZarLibrary.extractSingleFileToWriter(
        archive, "source.bin", output, null);
}
```

Both operations are synchronous and leave channels and streams open; callers
must close and, if appropriate, flush them. On callback failure, `ZarException`
retains the original Java exception as its cause. Do not concurrently use or
close the supplied objects during a call. A failed operation may leave a
partial archive or output.
Streaming creation writes regular-file entries without filesystem metadata or
deduplication; entry paths are archive-relative.

The optional JSON object for creation accepts `encoding_options` (including
`block_size` and `compression_level`), `password`, `aead`, and
`encryption_scope`; extraction accepts `password`, `passwords`, and `to`.
Pass `null` for defaults. Passwords are plaintext and should not be logged.

`ZarLibrary.CompressedStream` wraps an `InputStream` and/or `OutputStream`.
It provides byte-array reads and writes, standard input/output stream views,
explicit `flush`, and block checkpoints. Closing the wrapper or a view releases
native resources without flushing or closing the caller's streams. Flush
before waiting for a peer or closing. Calls are serialized; callbacks must not
reenter the wrapper. Callback failures are retained as the cause of
`ZarException`; stream views wrap that exception in `IOException`.

Use `StreamBlockId` checkpoints for caller-coordinated resume, or legacy mode
for the older format without IDs. Checkpoint UUIDs represent the 16 raw stream
ID bytes in network order. Resume requires acknowledgements and identical
replay; checksums do not authenticate or encrypt data. See the
[streaming guide](../../doc/streaming.md) for recovery details.

### Recoverable transfer

`sendRecoverableStream` and `receiveRecoverableStream` use the `ZARREC01`
protocol, not `CompressedStream`. Supply an `InputStream` source or
`OutputStream` destination and a `RecoveryConnector` that returns a fresh
`RecoveryConnection` with input and output streams. Each returned connection
is closed exactly once before reconnecting or returning. If the connector
throws before returning, it must clean up resources it created. Source and
destination remain open; the destination is not flushed.

The overloads without options use three total reconnects and a 100 ms delay.
`StreamRecoveryOptions` accepts a nonnegative reconnect limit and delay in
milliseconds. `EOFException`, `SocketTimeoutException`, and
`RecoveryException` with a `RecoveryErrorKind` are retryable for connector
and transport callbacks; other exceptions are fatal. Ordinary transport EOF
also triggers a retry. Source and destination errors are never retried.
Callback exceptions are propagated, and connection-close failures are attached
as suppressed exceptions. If transfer succeeds but close fails, an
`IOException` reports the cleanup failure with the close errors suppressed.

Connections must authenticate the same peer on every attempt and set
appropriate timeouts. Checksums do not encrypt or authenticate the transport.
An error can leave partial output, so stage it for atomic publication.
Acknowledgements mean written, not durable; a lost final acknowledgement
leaves completion uncertain. Recovery state exists only during the call.

## API

Each operation is available as a static Java method accepting a UTF-8 JSON
object string, for example:

```java
String response = ZarLibrary.createArchive(
    "{\"archive\":\"backup.zar\",\"paths\":[\"src\"]}");
```

`ZarLibrary.executeJson(operation, request)` is the generic dispatcher.
Success returns the JSON response string; request and archive failures throw
`ZarException`. In-memory extraction returns a JSON object whose values are
byte arrays. Password values in request JSON are plaintext secrets; obtain
them securely and do not log those request strings.

The `executeJson(operation, request, callbacks)` overload accepts
`ZarLibrary.ArchiveCallbacks` for progress, cooperative cancellation, and
interactive overwrite decisions. Individual callbacks may be null. Callbacks
can run concurrently on native worker threads and must be thread-safe;
exceptions are reported as the cause of `ZarException`. Cancellation and
callback errors do not roll back changes already made. Progress values use
the operation's units (usually bytes, paths for removal); `long` carries the
unsigned 64-bit native value. Summary event messages contain JSON.

Use `readCustomMetadata` to read the effective metadata map and
`updateCustomMetadata` to set and/or remove keys:

```java
ZarLibrary.updateCustomMetadata(
    "{\"archive\":\"backup.zar\",\"set\":{\"project\":\"example\",\"revision\":3}}");
String metadata = ZarLibrary.readCustomMetadata("{\"archive\":\"backup.zar\"}");
```

The read result is a JSON object. The update request takes a `set` object and
an optional `remove` array; it appends a metadata-only commit. Values are
strings, signed integers, or finite numbers, and updates require an unencrypted
archive.

## Searching archive files

With native access enabled, the C library configured as above, and an existing
`backup.zar`:

```java
import org.zar.jarlib.ffm.ZarLibrary;

public class GrepExample {
    public static void main(String[] args) throws Exception {
        String result = ZarLibrary.grepArchive(
            "{\"archive\":\"backup.zar\",\"file_filter\":\"*.txt\"," +
            "\"pattern\":\"(?i)TODO|FIXME\",\"before\":1,\"after\":1}");
        System.out.println(result);
    }
}
```

The result is JSON grouped by archive path, with files without matches
omitted. Each line has a one-based `line_number`, raw `bytes` as an array of
numbers without the terminator, and `is_match` to distinguish matches from
context. Parse the JSON without assuming the bytes are UTF-8. Request and
archive errors throw `ZarException`. See the
[grep contract](../czarlib/README.md#searching-archive-files) for glob,
regex, commit, encryption, integrity, and memory behavior.

## Examples

Compile the examples with Maven and run them from this module directory:

```sh
mvn package
java --enable-native-access=ALL-UNNAMED \
  -cp target/classes org.zar.jarlib.ffm.examples.BasicExample backup.zar README.md
java --enable-native-access=ALL-UNNAMED \
  -cp target/classes org.zar.jarlib.ffm.examples.ZarcExample create backup.zar src/
java --enable-native-access=ALL-UNNAMED \
  -cp target/classes org.zar.jarlib.ffm.examples.StreamingExample backup.zar README.md restored.md
```

`ZarcExample` supports `create|c`, `add|a`, `remove|r`, `join|j`, `check|k`,
`info|i`, `list|l`, `extract|e`, and `memory`. The integration tests cover
archive operations, custom metadata, option/error handling, encryption,
extraction, and concurrent calls.
