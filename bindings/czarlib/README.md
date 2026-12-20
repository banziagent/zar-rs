# czarlib

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

`czarlib` is the C ABI wrapper for the Rust `zarlib` archive library. It is
packaged as a workspace member in `bindings/czarlib/` and builds shared, static, and Rust
libraries. The public header is [`include/czarlib.h`](./include/czarlib.h).

For the exported function index, see the [C API reference](./API.md).

The interface provides a JSON operation dispatcher and callback-based streaming
functions.

## Build

From the repository root:

```sh
cargo build -p czarlib
```

The shared library is `target/debug/libczarlib.so` on Linux,
`target/debug/libczarlib.dylib` on macOS, and
`target/debug/czarlib.dll` on Windows. The static library is also produced.

Build and run the C integration tests:

```sh
cargo build -p czarlib
cc -std=c11 -Wall -Wextra -Werror -I bindings/czarlib/include \
  bindings/czarlib/tests/test_c_api.c -L target/debug -lczarlib \
  -Wl,-rpath,"$PWD/target/debug" -pthread -o /tmp/czarlib-test
/tmp/czarlib-test
```

Build the `zarc`-style C example:

```sh
cc -std=c11 -Wall -Wextra -Werror -I bindings/czarlib/include \
  bindings/czarlib/examples/zarc.c -L target/debug -lczarlib \
  -Wl,-rpath,"$PWD/target/debug" -o /tmp/zarc-c
/tmp/zarc-c --help
```

## Streaming

`czarlib_create_archive_from_readers` consumes named callback readers and writes
to an empty, seekable archive. `czarlib_extract_single_file_to_writer` reads a
seekable archive and writes one regular file to a callback writer. Callbacks are
synchronous and are not retained; short reads and writes are supported. See the
[header](./include/czarlib.h) for callback signatures, seek origins, status
codes, and pointer ownership. Callers must flush and close their streams; a
failure may leave partial output. Do not modify the archive during extraction.

The options argument is a UTF-8 JSON object. Creation accepts `block_size`
and `compression_level` either at the top level or in `encoding_options`, plus
`password`, `aead`, and `encryption_scope`. Block size must be 64 KiB to
32 MiB; automatic sizing (`0`) is not supported. Extraction accepts `password`,
per-commit `passwords`, and `to`. Creation does not deduplicate or preserve
filesystem metadata automatically. Optional `directories` is an array of
archive paths; `entries` contains non-file objects:

```json
{
  "directories": ["empty"],
  "entries": [
    {"type": "directory", "path": "other"},
    {"type": "symlink", "path": "link", "target": "other"},
    {"type": "named_pipe", "path": "pipe"},
    {"type": "unix_socket", "path": "socket"},
    {"type": "character_device", "path": "char", "major": 1, "minor": 2},
    {"type": "block_device", "path": "block", "major": 3, "minor": 4}
  ],
  "entry_metadata": [
    {"path": "empty", "platform": "unix", "owner": 1000, "group": 1000,
"permissions": 448, "modified_unix_millis": 1700000000000,
     "created_unix_millis": null, "accessed_unix_millis": null}
  ]
}
```

Create and add requests accept `input_passwords`, an object keyed by the exact
input path. Values are UTF-8 strings or byte arrays and apply only to encrypted
ZIP/7z/RAR source files, not to ZAR commit history. For example:

```json
{"archive":"backup.zar","paths":["secret.zip"],
 "input_passwords":{"secret.zip":[255,0,128],"secret.rar":"rar-password"}}
```

The `export_archive` operation is available in builds with the `archive-export`
feature (enabled by default for `czarlib`). It accepts `archive` and `output`,
plus optional `to`, `compression_level` (0–9), `compression_method`,
`seven_zip_filter`, `output_password`, `password`, `passwords`, and `overwrite`.
`output_password` protects exported ZIP/7z output or RAR data and headers;
`password` and `passwords` unlock encrypted source ZAR commits. Export format is
selected by output suffix: ZIP (`.zip`), 7z (`.7z`), RAR5 (`.rar`), or supported
TAR suffixes. Password encryption is available for ZIP, 7z, and RAR. For example:

```json
{"archive":"backup.zar","output":"backup.zip","output_password":"secure-output-password",
 "compression_method":"deflate"}
```

`compression_method` accepts `deflate`, `deflate64`, `bzip2`, `zstandard`, `xz`,
`ppmd`, `lzma`, `lzma2`, `rar`, `brotli`, `lz4`, `copy`, or `gzip`; invalid format/method
combinations are rejected. 7z filters accept `bcj-x86`, `bcj-ppc`, `bcj-ia64`,
`bcj-arm`, `bcj-arm64`, `bcj-arm-thumb`, `bcj-sparc`, `bcj-risc-v`, `bcj2`, and
`delta`. A failure leaves the old destination untouched.

Metadata requires `path` and `platform`; the other fields are optional.
Owner, group and permissions are unsigned 32-bit integers; times are signed
64-bit Unix milliseconds. Metadata can apply to files or non-file entries.
Paths must be unique across readers, directories and entries; metadata paths
must identify an input exactly once. Unknown fields in entries and metadata
are rejected. These options work in the C-based bindings as well. See the
[Rust streaming guide](../../doc/zarlib-developer-guide.md#streaming-regular-files)
for format and integrity limitations.

Build and run the [file-backed example](./examples/stream.c):

```sh
cc -std=c11 -Wall -Wextra -Werror -I bindings/czarlib/include \
  bindings/czarlib/examples/stream.c -L target/debug -lczarlib \
  -Wl,-rpath,"$PWD/target/debug" -o /tmp/czarlib-stream
/tmp/czarlib-stream input.bin archive.zar data.bin restored.bin
```

The example overwrites the archive and output files. Its `fseek` adapter
rejects offsets outside the platform's `long` range.

`czarlib_compressed_stream_new` creates a stateful transport over callbacks;
use its read, write, flush, block-ID and free functions for compressed
bidirectional streams. Callback contexts must outlive the handle and callers
must serialize access. Free does not flush. Flush before waiting for a peer or
freeing the handle. Resume requires caller-coordinated acknowledgements and
replay of identical blocks; the transport does not authenticate or encrypt
data. See the [header](./include/czarlib.h) and the
[streaming guide](../../doc/streaming.md) for the full contract.

`czarlib_send_recoverable_stream` and `czarlib_receive_recoverable_stream`
provide automatic reconnection with the separate `ZARREC01` protocol.
The connector supplies a fresh bidirectional callback stream on every
connection, and a release callback closes or otherwise releases it exactly
once before reconnecting or returning. Recovery-specific callback status
constants distinguish retryable connection errors from fatal errors; normal
source/destination callback failures are not retried. The connector must
authenticate the same peer on every connection and set timeouts. Neither
source nor destination is flushed or closed by the library.

Acknowledgements mean written, not durable, and the final acknowledgement can
be lost after the receiver completes. A failure may leave partial output.
Recovery state exists only during the call, and checksums neither encrypt nor
authenticate the transport. See the [header](./include/czarlib.h) and
[streaming guide](../../doc/streaming.md#library-apis) for ownership, retry
limits, and protocol details.

## C ABI and error handling

`czarlib_execute_json_with_callbacks` adds synchronous progress, cooperative
cancellation, and overwrite confirmation to supported operations without
changing the existing dispatcher. See the [header](./include/czarlib.h) for
event kinds, supported operations, thread-safety, ownership, and error semantics.

`remove_archive_commits` accepts `archive`, an array of commit IDs in `commits`,
optional `output`, and optional `password`/`passwords`. It returns
`{"replay_validated": true}` when all retained headers were replayed. Without
`output`, the input archive is replaced; referenced commits cannot be removed.
The typed `czarlib_remove_archive_commits` ABI accepts arbitrary password bytes,
including NUL and non-UTF-8 values. See the header for pointer ownership and
error handling.

`rename_archive_entries` takes a nonempty `renames` array of objects with
`from` and `to` canonical archive-relative paths and appends one commit.
Set `base` to rename against a base archive and overlay, with `archive` naming
the overlay. `password` unlocks existing history and encrypts the new commit;
`passwords` supplies per-commit history passwords. `aead` and
`encryption_scope` select encryption for the new commit. The typed
`czarlib_rename_archive_entries` ABI also accepts
arbitrary password bytes; see the header for its ownership and error contract.

`create_overlay_archive` takes `base` and `overlay` paths and creates an empty
overlay without replacing an existing file. `save_overlay_archive` takes
`base`, `overlay`, and `destination`, compacts the overlay into one commit,
and returns `{"commit_id":"..."}`. It atomically replaces an existing
destination. Optional `password` unlocks history and encrypts the saved
commit; `passwords` supplies per-commit history passwords. Encrypted overlay
commits require output encryption with at least the same scope. The output
encryption password must not be empty. Preserved
references also require matching data-encryption modes and, for encrypted
sources, the same password as the saved commit.

Overlay operations use JSON objects with `base` and `overlay` paths:

- `add_overlay` takes the same fields as `add_archive` except that `overlay`
  replaces `archive`; optional `folder` is a canonical archive-relative target.
  It returns the same warnings object as `add_archive`.
- `remove_overlay_entries` takes `paths`, an array of canonical
  archive-relative paths. `password` unlocks history and encrypts the new
  commit; `passwords` maps commit IDs to history passwords. `aead` and
  `encryption_scope` select the new commit encryption.
- `list_archive_with_overlay` accepts optional `to`, `password`, and
  `passwords`, and returns entries in the same format as `list_archive`.
- `read_custom_metadata_with_overlay` returns effective base-plus-overlay
  metadata. `update_overlay_custom_metadata` accepts `set` and `remove` as
  `update_custom_metadata` does; updates require unencrypted archives.
- `combine_archives` takes `base`, `overlay`, and `destination` and copies
  both histories without compaction. The destination must not exist and commit
  IDs must be unique.

All paths in these JSON requests are UTF-8 strings. The
underlying operations' platform and encrypted-history limitations apply.

Call `czarlib_execute_json(operation, request_json, &response, &error)`. On
success it returns `0` and sets `response` to an allocated JSON string. On
request or archive failure it returns `1` and sets `error`. Both output values
are initialized to null before the operation starts. Release either returned
string with `czarlib_string_free`; do not call `free()` on it.

The operation dispatcher does not retain pointers from the request and is safe
to call concurrently from multiple threads. Input and output strings must be
UTF-8. In all JSON operation, bounded-reader, and stream options, `password`,
`new_password`, and each `passwords` value accept either a UTF-8 string or an
array of integers from 0 to 255, for example
`{"password":[255,0,128],"passwords":{"00000001":[254,0]}}`.
An empty array is an empty password, not an omitted password. The `default`
key in `passwords` is an alternative to `password`, not an additional default.
A request containing a password
contains plaintext credentials; avoid logging it and clear mutable request
buffers after use.

`create_archive` and `add_archive` import the contents of `.zip`, `.7z`, `.rar`, `.iso`, `.tar`,
`.tar.gz`, `.tgz`, and `.gz` paths in their `paths` arrays, preserving the entry paths
inside each source archive. This behavior is shared by the C, C++, Go, C#, Java,
and Python bindings. WASI supports only unencrypted ZIP/7z/RAR input. The C
binding supports per-source encrypted ZIP/7z/RAR passwords; ZIP/7z/RAR links are
not supported. Multi-volume RAR archives and RAR special entries are rejected.
ISO import reads ISO 9660, preferring Rock Ridge over Joliet and the primary
namespace. ISO links, special entries, and UDF-only images are not supported.
ISO import is limited to 100,000 entries, 16 MiB of directory metadata, and
64 directory levels.
TAR symbolic links are preserved where the host supports them, hard
links are imported as regular files, and TAR special entries are not supported.

The C operation dispatcher also supports archive-level custom key/value
metadata:

```sh
zarc meta backup.zar --set project=example
zarc meta backup.zar
zarc meta backup.zar --remove project
```

The equivalent C requests use `read_custom_metadata` with
`{"archive":"backup.zar"}` or `update_custom_metadata` with a `set` object
and/or `remove` array:

```c
char *metadata = NULL;
char *error = NULL;
int status = czarlib_execute_json(
    "update_custom_metadata",
    "{\"archive\":\"backup.zar\",\"set\":{\"project\":\"example\",\"revision\":3}}",
    &metadata,
    &error
);
```

`read_custom_metadata` returns a JSON object; `update_custom_metadata`
returns JSON `null`. Values are strings, signed integers, or finite numbers.
Each update appends a commit without file changes and requires an unencrypted
archive. This metadata is separate from per-file permissions and timestamps.

```c
#include "czarlib.h"
#include <stdio.h>

int main(void) {
    const char *request =
        "{\"archive\":\"backup.zar\",\"paths\":[\"src\",\"README.md\"]}";
    char *response = NULL;
    char *error = NULL;
    int status = czarlib_execute_json(
        "create_archive", request, &response, &error);
    if (status != 0) {
        fprintf(stderr, "create failed: %s\n", error ? error : "wrapper error");
        czarlib_string_free(error);
        return status;
    }
    puts(response);
    czarlib_string_free(response);
    return 0;
}
```

All requests are JSON objects. File paths are strings; `paths` must be an
array. Numeric and boolean values are validated rather than silently coerced.
The output shapes follow the corresponding Python API:

| Operation | Required request fields | Useful optional fields |
|---|---|---|
| `create_archive` | `archive`, `paths` | `commit_name`, `commit_description`, `block_size`, `compression_level`, `strict`, `overwrite`, `save_metadata`, `save_modification_time`, `save_creation_time`, `save_access_time`, `include_special_files`, `verbose`, `password`, `aead`, `encryption_scope`, `include_files`, `exclude_files`, `include_folders`, `exclude_folders` |
| `add_archive` | `archive`, `paths` | `commit_name`, `commit_description`, same encoding, scan, and filter fields as create; `password`, `passwords`, `aead`, `encryption_scope` |
| `remove_archive` | `archive`, `paths` | `password`, `passwords`, `aead`, `encryption_scope` |
| `rename_archive_entries` | `archive`, `renames` | `base`, `password`, `passwords`, `aead`, `encryption_scope` |
| `create_overlay_archive` | `base`, `overlay` | — |
| `save_overlay_archive` | `base`, `overlay`, `destination` | `block_size`, `compression_level`, `password`, `passwords`, `aead`, `encryption_scope` |
| `add_overlay` | `base`, `overlay`, `paths` | `folder`, same options as `add_archive` |
| `remove_overlay_entries` | `base`, `overlay`, `paths` | `password`, `passwords`, `aead`, `encryption_scope` |
| `list_archive_with_overlay` | `base`, `overlay` | `to`, `password`, `passwords`, `details` |
| `read_custom_metadata_with_overlay` | `base`, `overlay` | — |
| `update_overlay_custom_metadata` | `base`, `overlay` | `set`, `remove` |
| `combine_archives` | `base`, `overlay`, `destination` | — |
| `join_archive` | `archive`, `from_id`, `to_id` | `block_size`, `compression_level`, `password`, `passwords`, `new_password`, `aead`, `encryption_scope` |
| `join_archive_bytes` | `archive_bytes`, `from_id`, `to_id`, `limits` | `password`, `passwords`, `new_password`, `aead`, `encryption_scope` |
| `remove_archive_bytes` | `archive_bytes`, `paths`, `limits` | `password`, `passwords`, `new_password`, `aead`, `encryption_scope` |
| `rename_archive_bytes` | `archive_bytes`, `renames`, `limits` | `password`, `passwords`, `new_password`, `aead`, `encryption_scope` |
| `update_custom_metadata_bytes` | `archive_bytes`, `limits` | `set`, `remove`, `password`, `passwords`, `new_password`, `aead`, `encryption_scope` |
| `list_archive_bytes` | `archive_bytes`, `limits` | `from`, `to`, `commit_names`, `password`, `passwords` |
| `read_custom_metadata_bytes` | `archive_bytes`, `limits` | `from`, `to`, `commit_names`, `password`, `passwords` |
| `list_commit_ids_bytes` | `archive_bytes`, `limits` | |
| `resolve_commit_name_bytes` | `archive_bytes`, `name`, `limits` | `password`, `passwords` |
| `apply_selected_view_bytes` | `archive_bytes`, `target_bytes`, `limits` | `from`, `to`, `commit_names`, `password`, `passwords`, file/folder filters, `include_metadata`, `include_special_entries` |
| `remove_archive_commits_bytes` | `archive_bytes`, `commits`, `limits` | `password`, `passwords` |
| `update_commit_details_bytes` | `archive_bytes`, `commit`, `limits` | `name`, `description`, `password`, `passwords` |
| `change_archive_encryption_bytes` | `archive_bytes`, `from_id`, `to_id`, `mode`, `limits` | `password`, `passwords`, `new_password`, `aead`, `encryption_scope` |
| `append_archive_bytes` | `base_bytes`, `overlay_bytes`, `limits` | `password`, `passwords`, `new_password`, `aead` |
| `undo_archive` | `archive`, `commits` | — |
| `encrypt_archive_commits` | `archive`, `from_id`, `to_id`, `new_password` | `output`, `aead`, `encryption_scope`, `password`, `passwords`, `strict` |
| `change_encryption_for_commits` | `archive`, `from_id`, `to_id`, `new_password` | `output`, `aead`, `encryption_scope`, `password`, `passwords`, `strict` |
| `decrypt_archive_commits` | `archive`, `from_id`, `to_id` | `output`, `password`, `passwords`, `strict` |
| `check_archive` | `archive` | `recover`, `password`, `passwords` |
| `info_archive` | `archive` | `verbose`, `password`, `passwords`, `include_blocks` |
| `cross_commit_references` | `archive` | `password`, `passwords` |
| `list_archive` | `archive` | `from`, `to`, `commit_names`, `password`, `passwords`, `details` |
| `diff_archive` | `archive`, `start`, `end` | `password`, `passwords` |
| `update_commit_details` | `archive`, `commit` | `name`, `description`, `password`, `passwords` |
| `grep_archive` | `archive`, `file_filter`, `pattern` | `before`, `after`, `to`, `password`, `passwords` |
| `extract_archive` | `archive`, `destination` | `dry_run`, `from`, `to`, `commit_names`, `password`, `passwords`, `collision`, `existing`, `restore_metadata`, `restore_symlinks`, `restore_devices`, `skip_unselected_frame_validation`, `validate_on_read`, file/folder filters |
| `extract_archive_to_memory` | `archive` | `from`, `to`, `commit_names`, `password`, `passwords`, `size_limit`, `offset`, file/folder filters |
| `extract_archive_bytes` | `archive_bytes`, `limits`, `max_total_size` | `from`, `to`, `commit_names`, `password`, `passwords`, file/folder filters |

`join_archive_bytes` returns the joined archive as an array of byte values.
`archive_bytes` is an array of integers from 0 to 255. Its required `limits`
object must provide all of `max_archive_bytes`, `max_commits`,
`max_total_header_size`, `max_frame_payload_size`, `max_uncompressed_block_size`,
`max_blocks`, `max_logical_header_size`, `max_memory_kib`, `max_iterations`,
`max_parallelism`, and `max_total_kib_iterations` as non-negative integers.
The archive size limit also bounds cumulative expanded blocks and declared file
sizes. The password-work limits constrain history key derivation; joining
encrypted history requires `new_password` and an appropriate encryption scope.
These limits apply to archive processing, not the memory used to parse or
serialize JSON byte arrays.

`extract_archive_bytes` uses the same byte-array input and required limits,
and returns a JSON object mapping paths to byte arrays. Its required
`max_total_size` caps the cumulative selected file size; extraction also
limits cumulative expanded block work based on that value. Input size is
limited by `max_archive_bytes`. Password-work limits are checked before
decrypting history. JSON parsing and serialization are not covered by these
limits.

The other `*_bytes` operations use the same required limits and byte-array
representation. Listing and metadata reads support commit selection and check
password-work limits before decrypting history. Remove, rename and metadata
update return new archive bytes and require `new_password` to encrypt the new
commit when the history is encrypted. They do not modify their input; the
archive-size limit also applies to their output.

The callback-enabled JSON dispatcher supports progress and cancellation for
`join_archive_bytes`, `extract_archive_bytes`, `list_archive_bytes`,
`read_custom_metadata_bytes`, `list_commit_ids_bytes`,
`resolve_commit_name_bytes`, `apply_selected_view_bytes`,
`remove_archive_bytes`, `rename_archive_bytes`, `update_custom_metadata_bytes`,
`remove_archive_commits_bytes`, `update_commit_details_bytes`,
`change_archive_encryption_bytes`, and `append_archive_bytes`. Advance events
count actual archive bytes read, including repeated reads; cancellation is
cooperative at I/O boundaries and cannot interrupt CPU-bound work. Overwrite
callbacks are rejected.

`remove_archive_commits_bytes` and `update_commit_details_bytes` rewrite
bounded snapshots, preserving encrypted commits and requiring passwords for
the encrypted history. Password-work limits apply per traversal, and these
rewrites can traverse the archive more than once.

`change_archive_encryption_bytes` supports `mode` values `encrypt`,
`reencrypt` (already-encrypted commits only), and `decrypt`. The first two
require `new_password`; decrypt rejects it. All encrypted commits must be
unlockable, and references may not cross the transformed range boundary.
The archive-size limit also bounds expanded data and output.

`append_archive_bytes` appends a single unencrypted, self-contained overlay
commit to a bounded base snapshot, assigning a fresh commit ID. With
`new_password`, it encrypts the appended commit and accepts history passwords;
without it, both snapshots must be unencrypted. Both inputs and the output are
bounded by `max_archive_bytes`; the encrypted append also bounds expanded data.

`czarlib_execute_reader_json` performs bounded `list`, `metadata`, `extract`,
`commit_ids`, `resolve_name`, or `materialize` directly on a caller-owned
seekable stream. Its options match the corresponding byte-array operation
without `archive_bytes`. Commit IDs are eight-character hexadecimal strings;
name lookup requires a unique exact match. `commit_ids` does not decrypt
headers or apply password-work limits.
`czarlib_execute_reader_json_with_callbacks` additionally supports progress and
cancellation. Advance events count bytes actually read, including repeated reads;
they are not a completion percentage. Cancellation is cooperative at I/O
boundaries and cannot interrupt CPU-bound work. Overwrite callbacks are rejected.

Materialization adds the selected metadata and special entries to an
unencrypted, single-commit `target_bytes` archive. The caller must put exactly
the selected regular files and their intended contents in the target first;
only file paths are checked, not content equality. `include_metadata` and
`include_special_entries` default to true. Both input archives and output are
subject to `max_archive_bytes`. The source must remain unchanged throughout
reader calls and its position is not preserved. JSON parsing and response
allocation are outside the archive-processing limits.

These three operations accept an inclusive commit range using `from` and/or
`to`, or `commit_names`, an array of fnmatch patterns (not combined with the
range). Only selected commits' changes are applied; unnamed commits do not
match name patterns. Earlier commits may supply referenced data. New and
rewritten names are public but cannot be authenticated while locked; legacy
encrypted names require passwords until rewritten. Extraction still requires
passwords for encrypted content and does not validate unselected, unreferenced data.
These JSON fields are shared by the C++, Go,
C#, Java, Lua, and WASI JSON interfaces.

For `extract_archive`, `skip_unselected_frame_validation` defaults to false.
When true, indexed unselected frames may not be checked; selected frames and
the index are still validated, and archives without an index are scanned.
`validate_on_read` defaults to true. Setting it to false disables the
additional frame checksum check when reading output data, so changes to the
archive after initial validation may go undetected. Keep the archive unchanged
during extraction.

`diff_archive` compares complete commit snapshots. It returns an object with
`added`, `removed`, and `changed` objects keyed by archive path. Each value
has `old_size` and `new_size` in bytes; a missing side is `null`, and non-file
entries have size zero. Content, type, and stored metadata changes are
included. Reversing `start` and `end` reverses the comparison. Equal IDs compare
the selected commit with its predecessor, or an empty snapshot for the first.

Create and add accept `commit_name` and `commit_description`. Use
`update_commit_details` to edit the selected commit: omit `name` or
`description` to keep it, use a string to set it, or `null` to remove it.
At least one field must be provided. `info_archive` reports names publicly for
new and rewritten commits; descriptions and legacy encrypted names require
unlocking. It returns `null` for absent or unavailable fields. The update rewrites the archive
without changing commit IDs and requires the selected commit's password if
encrypted. Names contain 1-64 ASCII letters, digits, underscores or periods;
descriptions contain at most 8 lines of up to 128 Unicode characters each.

## Searching archive files

`grep_archive` searches regular files without extracting them. `archive`,
`file_filter`, and `pattern` are required JSON strings. The case-sensitive
`file_filter` glob selects archive-relative paths before searching; `"*"`
selects all regular files and `"*.txt"` also matches files in subdirectories.
`pattern` is a line-based `fancy_regex` byte regex, not a C regex. It supports
lookaround and backreferences; use `(?i)` for case-insensitive matching.
`before` and `after` are non-negative context-line counts, both defaulting
to zero. Overlapping context is returned once.

For an existing `backup.zar`, this complete C example prints the JSON result:

```c
#include "czarlib.h"
#include <stdio.h>

int main(void) {
    char *response = NULL;
    char *error = NULL;
    int status = czarlib_execute_json(
        "grep_archive",
        "{\"archive\":\"backup.zar\",\"file_filter\":\"*.txt\","
        "\"pattern\":\"(?i)TODO|FIXME\",\"before\":1,\"after\":1}",
        &response, &error);
    if (status != 0) {
        fprintf(stderr, "grep failed: %s\n", error ? error : "wrapper error");
    } else {
        puts(response);
    }
    czarlib_string_free(response);
    czarlib_string_free(error);
    return status;
}
```

Results are ordered by path and line number, for example:

```json
[{"path":"file.txt","lines":[{"line_number":1,"bytes":[104,105],"is_match":true}]}]
```

`line_number` is one-based; `bytes` is an array of byte values without the
LF or CRLF terminator, not a text string. `is_match` distinguishes matches
from context. Files without matches are omitted and no matches returns `[]`.
Non-UTF-8 data is preserved, although regex matching is Unicode-aware and
cannot match invalid bytes individually. Inline Unicode mode changes such as
`(?-u:...)` are not supported.

`to` optionally selects an eight-hex-digit commit ID (latest by default).
For encrypted archives, `password` is a UTF-8 fallback and `passwords` maps
commit IDs to UTF-8 passwords; a specific password takes precedence. Unlike
partial listing, grep fails if required headers or selected data cannot be
unlocked. Invalid regexes, authentication failures, and integrity errors are
reported as errors; keep the archive unchanged during the search.

Selected files are fully read and checked, including files with no matches;
unselected block payloads are not checked. Native searches run in parallel;
WASI searches sequentially. The JSON
dispatcher returns the complete result, not a stream; memory includes
returned lines, context, decoded blocks, and the longest line. See the
[Rust guide](../../doc/zarlib-developer-guide.md#searching-files) for details.

## Other options

Timestamp options are opt-in. Creation- or access-time recording fails if a stored entry
has no available timestamp. Access times depend on filesystem policies and may
change during reads. Imported archives use staging-time filesystem
timestamps. ZAR extraction with `restore_metadata` enabled restores recorded
modification and access times; creation-time restoration is platform-dependent.
The old `save_dates` key is rejected.

Supported block sizes are `0` (automatic) or 64 KiB through 32 MiB;
compression levels are -7 through 22. Filter values are arrays of fnmatch
patterns. The `remove_archive` paths are archive-relative names, not filesystem
paths to delete. Join endpoints are inclusive eight-hex-digit commit IDs.
`undo_archive` removes the given positive number of trailing commits. It
validates and atomically replaces the archive, and rejects any request that
would remove the first commit.

For password encryption, set `"password"` and optionally `"aead"` and
`"encryption_scope"` on a `create_archive` or `add_archive` request. The `aead`
value is `"aes-256-gcm"` (the default) or `"chacha20-poly1305"`. The scope is
`"data"`, `"header"`, or `"header-and-data"` (the default). Data-only encryption
leaves the logical header readable, so `info_archive` and `list_archive` can
inspect it without a password, while extraction of its data blocks still
requires the password. `info_archive` reports each commit's header/data
encryption status and AEAD algorithm.

Listing and extraction skip commits whose encrypted headers have no supplied
password, so their results can be a partial view of the archive. Extraction
still fails when a visible commit's data is encrypted and its password is
unavailable. An incorrect password fails authentication.

The optional `"passwords"` object maps eight-hex-digit commit IDs to passwords.
The `"password"` field remains a default password and is tried for every
encrypted commit without a specific entry. For example, callers can append a
new commit with `"password":"new-password"` and unlock an earlier commit with
`"passwords":{"00000001":"old-password"}`. Use the same `password` value alone
when all encrypted commits share a password. Read operations accept this same
shape.

`cross_commit_references` returns an array of objects with `referencing_commit`,
`source_commit`, and `path`. It requires passwords for all encrypted headers,
so the result is complete. `info_archive` includes a
`cross_commit_reference_count` for each commit; it is `null` when that header
is locked. The C++, Go, C#, Java, and WASI bindings share these JSON shapes.

For detailed inspection, set `details: true` on `list_archive` or
`list_archive_with_overlay`. Each entry gains a `details` object containing
`compressed_size`, `compression_ratio`, `owner`, `group`, `permissions`,
`metadata_platform`, and `modified_unix_millis`, `created_unix_millis`, and
`accessed_unix_millis`. Missing values are null. File entries also gain
`offset_in_block` and `source_commit`. Compressed sizes are estimates based on
the mean block compression ratio; `compression_ratio` is a fraction, not a
percentage. Referenced files may have unknown compression values. Requesting
details can read and decompress block data. Overlay listing preserves the
existing behavior of skipping locked headers, so provide passwords for all
relevant commits when a complete listing is required.

`info_archive` includes `created_unix_millis`, `user`, `header_changes`, and
`cross_commit_references`, in addition to the reference count. These are null
when the header is locked or the value was not recorded. Set
`include_blocks: true` to enable verbose inspection and add `blocks` to each
commit: each block has `index`, `compressed_size`, `ratio_percent`,
`file_count`, and `file_groups`. For locked headers, block file counts and
groups are null; compression ratios may also be null. Verbose `details` includes
`header_changes` and `entry_metadata` counts.

`encrypt_archive_commits`, `change_encryption_for_commits`, and
`decrypt_archive_commits` transform the inclusive
`from_id`–`to_id` range in physical commit order. Encryption uses
`new_password` for the transformed commits; `password` and `passwords` supply
the current passwords for commits that are already encrypted. Decryption uses
those same current-password fields. Both operations work in place by default.
Set `output` to write the result to another path; it must not identify the
input archive. If an encrypted commit in the selected range has no current
password, `strict: true` fails the operation, while the default `false` leaves
that commit unchanged. Wrong passwords fail in either mode.
`change_encryption_for_commits` leaves unencrypted commits unchanged, unlike
`encrypt_archive_commits`. Rewriting is
staged and validated before the destination is replaced.

```json
{
  "archive": "backup.zar",
  "from_id": "00000002",
  "to_id": "00000003",
  "output": "encrypted-copy.zar",
  "new_password": "read-from-a-secure-prompt",
  "aead": "chacha20-poly1305",
  "encryption_scope": "header-and-data",
  "passwords": {"00000002": "old-commit-password"},
  "strict": true
}
```

```c
char *response = NULL;
char *error = NULL;
int status = czarlib_execute_json(
    "create_archive",
    "{\"archive\":\"secret.zar\",\"paths\":[\"secrets\"],"
    "\"password\":\"read-from-a-secure-prompt\","
    "\"aead\":\"chacha20-poly1305\"}",
    &response,
    &error
);
if (status != 0) {
    fprintf(stderr, "create failed: %s\n", error ? error : "wrapper error");
    czarlib_string_free(error);
    return status;
}
czarlib_string_free(response);

status = czarlib_execute_json(
    "extract_archive",
    "{\"archive\":\"secret.zar\",\"destination\":\"restored\","
    "\"password\":\"read-from-a-secure-prompt\"}",
    &response,
    &error
);
if (status != 0) {
    fprintf(stderr, "extract failed: %s\n", error ? error : "wrapper error");
    czarlib_string_free(error);
    return status;
}
czarlib_string_free(response);
```

In production code, populate password fields from a secure prompt, do not
hardcode it in the request, and avoid logging the JSON request because it
contains the plaintext password. Fresh key and nonce material is generated
internally and the password-derived wrapping key uses Argon2id. `add_archive`
can append a new encrypted commit when supplied credentials for any encrypted
history it validates. `remove_archive` accepts `password` as both the default
history password and the new removal commit's encryption password; `passwords`
supplies per-commit history passwords. `aead` and `encryption_scope` select
its encryption. `join_archive` uses `password` and `passwords` for history;
`new_password` optionally encrypts the joined output with `aead` and
`encryption_scope`. Locked commits without a supplied password are retained
unchanged by join; inspect its warnings. Without an output password, removal
appends an unencrypted header and joining produces an unencrypted commit, even
when the history was encrypted. Supplying `new_password` to join requires all
selected commits to be readable.

`extract_archive_to_memory` returns a JSON object mapping archive paths to
arrays of byte values, since JSON has no byte-string type. Its optional
`offset` applies to every file and `size_limit` caps the number of bytes
returned per file after the offset.

## Examples

The small example program is a C counterpart to the Python `zarc-py` example.
It supports the familiar command names and aliases:

```sh
/tmp/zarc-c create backup.zar src/ README.md
/tmp/zarc-c add backup.zar config.toml
/tmp/zarc-c list backup.zar
/tmp/zarc-c info backup.zar
/tmp/zarc-c check backup.zar
/tmp/zarc-c extract backup.zar restored
/tmp/zarc-c remove backup.zar obsolete.txt
/tmp/zarc-c join backup.zar --from 00000001 --to 00000002
```

The examples and integration test also demonstrate overwrite, file filters,
commit selection, extraction policies, in-memory extraction, encryption,
validation failures, and concurrent calls. Native `zarlib` tests remain in the
Rust crate and are still run by `cargo test -p zarlib`.
