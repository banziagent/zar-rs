# cxxzarlib

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

JSON `password`, `new_password`, and `passwords` values accept UTF-8 strings
or arrays of byte integers, including non-UTF-8 values and NUL. See the
[C JSON password contract](../czarlib/README.md#c-abi-and-error-handling).

Include `cxxzarlib/controls.hpp` to call `execute_json_with_callbacks` with
progress, cancellation and overwrite callbacks. Callbacks may run concurrently;
exceptions are rethrown after the operation returns. See the
[C callback contract](../czarlib/include/czarlib.h) for supported operations,
event meanings and partial-output caveats.

`cxxzarlib` provides a C++ interface to `zarlib` using the
[CXX bridge](https://cxx.rs/). It exposes the same JSON operation dispatcher as
[`czarlib`](../czarlib/README.md), but uses `rust::Str`, `rust::String`, and
`rust::Error` at the C++ boundary instead of manually managed C strings. Its
generic dispatcher supports all `czarlib` operations, including custom metadata
read and update. Request fields, validation, output shapes, password handling,
filters, and archive semantics are shared with `czarlib`. Create and Add
requests may include `.zip`, `.7z`, `.tar`, `.tar.gz`, or `.tgz` source paths;
their contents are imported into the resulting ZAR using the source archive's
internal paths.
The dispatcher also supports `export_archive` when `czarlib` is built with
`--features archive-export`; see the C JSON schema for its request fields.

For the C++ declarations and streaming API index, see the
[cxxzarlib API reference](./API.md).

Overlay workflows are available through `execute_json`, including `add_overlay`,
`remove_overlay_entries`, `list_archive_with_overlay`, overlay metadata and
`combine_archives`; their request schemas are in the C binding guide.
The dispatcher also supports encrypted removal and join and
`change_encryption_for_commits` using those same schemas.
For inspection, use `details: true` in list requests and `include_blocks: true`
in info requests; see the [C schema](../czarlib/README.md).

Call `execute_json("cross_commit_references", request)` to enumerate references;
the request and result are described in the C binding guide.
Call `execute_json("grep_archive", request)` to search files; its JSON schema
is documented in the C binding guide.
Call `execute_json("diff_archive", request)` to compare commits using the
[C diff schema](../czarlib/README.md).
Call `execute_json("update_commit_details", request)` to edit commit details
using the [C request schema](../czarlib/README.md).

The C++ wrapper's `execute_json` dispatcher supports archive-level custom
key/value metadata through `read_custom_metadata` and
`update_custom_metadata`. For example:

```cpp
auto response = cxxzarlib::execute_json(
    "update_custom_metadata",
    R"({"archive":"backup.zar","set":{"project":"example","revision":3}})");
```

`read_custom_metadata` returns the effective values as a JSON object.
`update_custom_metadata` accepts a `set` object and/or `remove` array, returns
JSON `null`, and appends a commit without file changes. Values are strings,
signed integers, or finite numbers; metadata updates require an unencrypted
archive. See the [`czarlib` guide](../czarlib/README.md) for the full request
shape.

## Build

From the repository root:

```sh
cargo build -p cxxzarlib
```

Cargo generates the bridge header below
`target/debug/build/cxxzarlib-*/out/cxxbridge/include/cxxzarlib/src/lib.rs.h`
and a static library at `target/debug/libcxxzarlib.a`.

Build the C++ command-line example, which supports the same commands and
shortcuts as the C example:

```sh
BRIDGE_INCLUDE=$(find target/debug/build/cxxzarlib-* \
  -path '*/out/cxxbridge/include' -type d -print -quit)
CXX_INCLUDE=$(find "$HOME/.cargo/registry/src" \
  -path '*/cxx-*/include' -type d -print -quit)
c++ -std=c++14 -Wall -Wextra -Werror \
  -I "$BRIDGE_INCLUDE" -I "$CXX_INCLUDE" \
  bindings/cxxzarlib/examples/zarc.cpp target/debug/libcxxzarlib.a \
  -ldl -lpthread -lm -o /tmp/zarc-cxx
```

Example commands:

```sh
/tmp/zarc-cxx create backup.zar src/ README.md
/tmp/zarc-cxx add backup.zar config.toml
/tmp/zarc-cxx list backup.zar
/tmp/zarc-cxx info backup.zar
/tmp/zarc-cxx check backup.zar
/tmp/zarc-cxx extract backup.zar restored
/tmp/zarc-cxx remove backup.zar obsolete.txt
/tmp/zarc-cxx join backup.zar --from 00000001 --to 00000002
```

The CXX include directory is part of the installed `cxx` crate. If you use a
non-default Cargo target directory, update the bridge-header path accordingly.

## Tests

The native C++ integration test exercises the bridge and supported operations,
including custom metadata, create/add/remove/join/undo, info/list/check,
filesystem and in-memory extraction, commit encryption/decryption, filters,
existing-file behavior, AES-GCM and ChaCha20-Poly1305 encryption, per-commit
passwords, error handling, and concurrent calls.

```sh
cargo build -p cxxzarlib
BRIDGE_INCLUDE=$(find target/debug/build/cxxzarlib-* \
  -path '*/out/cxxbridge/include' -type d -print -quit)
CXX_INCLUDE=$(find "$HOME/.cargo/registry/src" \
  -path '*/cxx-*/include' -type d -print -quit)
c++ -std=c++17 -Wall -Wextra -Werror \
  -I bindings/cxxzarlib/include -I "$BRIDGE_INCLUDE" -I "$CXX_INCLUDE" \
  bindings/cxxzarlib/tests/test_cpp_api.cpp target/debug/libcxxzarlib.a \
  -ldl -lpthread -lm -o /tmp/cxxzarlib-test
/tmp/cxxzarlib-test
```

The separate `info.cpp` example demonstrates direct API use. Compile it with
the same include paths and linker flags, substituting
`bindings/cxxzarlib/examples/info.cpp` and `/tmp/cxxzarlib-info` in the command above.
The `zarc.cpp` example provides command-style use with `create|c`, `add|a`,
`remove|r`, `join|j`, `check|k`, `info|i`, `list|l`, and `extract|e`.

## API

`cxxzarlib::CompressedStream` in `cxxzarlib/stream.hpp` wraps caller-owned
input and/or output streams. `read` and `write` may make partial progress;
`flush` emits buffered blocks and flushes the output. Destruction does not
flush. Streams must outlive the wrapper, and calls must be serialized.
Block IDs support caller-coordinated resume at block boundaries; legacy mode
does not provide IDs. Checksums do not authenticate or encrypt the data.
See the [streaming guide](../../doc/streaming.md) for recovery requirements.

### Automatic recovery

`send_recoverable_stream(source, connector, options)` and
`receive_recoverable_stream(destination, connector, options)` use the separate
`ZARREC01` protocol, not `CompressedStream`. A `RecoveryConnector` returns a
fresh `std::unique_ptr<RecoveryConnection>` for each connection. Implement its
`read`, `write`, `flush`, and `close` methods; reads and writes may be short,
zero read means EOF, and a zero write fails. The connector must authenticate
the same peer each time and set transport timeouts. Its connection is closed
before reconnecting or returning, then destroyed. Source and destination remain
caller-owned; the destination is not flushed.

`StreamRecoveryOptions` defaults to three reconnects and a 100 ms delay;
zero reconnects disables retries. Throw `std::system_error` with a
corresponding `std::errc` for retryable broken pipe, connection aborted,
reset or refused, not connected, timeout, or would-block errors. Unexpected
EOF also triggers reconnection. Other exceptions fail the transfer and are
re-thrown. If `close` fails, `RecoveryError` exposes the optional transfer
exception, each recorded close exception, and whether recording a close
exception failed. These can be inspected with `std::rethrow_exception`.

Acknowledgements confirm writes, not durability; a lost final acknowledgement
can leave completion uncertain. Errors can leave partial output. Recovery
state is in memory only, and the protocol supplies neither encryption nor
authentication. See the [streaming guide](../../doc/streaming.md#library-apis).

The generated header declares:

```cpp
rust::String cxxzarlib::execute_json(
    rust::Str operation,
    rust::Str request_json
);
```

For selected commit removal, the generated bridge also exposes
`remove_archive_commits(archive, commits, options)`, returning whether retained
history was replay-validated. `RemoveCommitsOptions` uses `has_output` and
`has_password` to distinguish absent values from empty ones; `password` and
each `CommitPassword::password` are arbitrary bytes. Without an output path the
input is replaced. Callers must protect and clear their own password buffers.

`rename_archive_entries(archive, renames, options)` moves a nonempty
`rust::Vec<ArchiveRename>` in one commit. `RenameOptions::has_base` selects an
overlay base. `has_password` distinguishes an absent password from an empty
one: the supplied bytes unlock history and encrypt the new commit. The
`passwords` list supplies per-commit history passwords; `aead` and
`encryption_scope` select encryption, with empty strings using the C defaults.
Password buffers remain caller-owned and must be cleared by the caller.

Call it with any operation and JSON request supported by the C binding. Every
operation and its fields are documented in
[`czarlib/README.md`](../czarlib/README.md). For example:

```cpp
#include "cxxzarlib/src/lib.rs.h"
#include "rust/cxx.h"
#include <iostream>

int main() {
    try {
        auto response = cxxzarlib::execute_json(
            "list_archive",
            R"({"archive":"backup.zar"})");
        std::cout << response.c_str() << '\n';
    } catch (const rust::Error &error) {
        std::cerr << "archive operation failed: " << error.what() << '\n';
        return 1;
    }
}
```

Malformed requests, unsupported operations, and archive-operation failures are
reported as `rust::Error` exceptions. The bridge does not retain either input
string. Password-bearing JSON requests contain plaintext credentials: obtain
passwords securely and do not log those request strings.

## Searching archive files

For an existing `backup.zar`, search `.txt` paths for a case-insensitive
regex and include one line of context on each side:

```cpp
#include "cxxzarlib/src/lib.rs.h"
#include "rust/cxx.h"
#include <iostream>

int main() {
    try {
        auto result = cxxzarlib::execute_json(
            "grep_archive",
            R"({"archive":"backup.zar","file_filter":"*.txt","pattern":"(?i)TODO|FIXME","before":1,"after":1})");
        std::cout << result.c_str() << '\n';
    } catch (const rust::Error &error) {
        std::cerr << "grep failed: " << error.what() << '\n';
        return 1;
    }
}
```

The response is JSON grouped by archive path. Each line has a one-based
`line_number`, a `bytes` array, and `is_match` to distinguish matches from
context; files without matches are omitted. Use a JSON parser to consume the
result and preserve the byte arrays rather than assuming UTF-8. See the
[grep contract](../czarlib/README.md#searching-archive-files) for glob,
regex, commit, encryption, integrity, and memory behavior.

## C++ streams

The native wrapper in `include/cxxzarlib/stream.hpp` provides
`create_archive_from_readers` and
`extract_single_file_to_writer` using standard C++ streams. It uses the C
streaming ABI in `czarlib`, is built into `libcxxzarlib.a`, and does not
change the existing CXX bridge.

`inspect_archive_stream` supports bounded `list`, `metadata`, `extract`,
`commit_ids`, `resolve_name`, and `materialize`
on a seekable input stream, using the C reader API's JSON options and limits.
The source must remain unchanged, and its position is not preserved.
The overload accepting `ArchiveCallbacks` supports progress and cancellation.
Advance events count actual bytes read, including repeated reads; cancellation
is cooperative at I/O boundaries. Overwrite callbacks are rejected.

```cpp
#include "cxxzarlib/stream.hpp"
#include <sstream>

std::istringstream input("hello");
std::stringstream archive(std::ios::in | std::ios::out | std::ios::binary);
cxxzarlib::create_archive_from_readers(archive, {{"hello.txt", input}});
std::ostringstream output;
auto bytes = cxxzarlib::extract_single_file_to_writer(archive, "hello.txt", output);
```

Both calls are synchronous and retain no references. Input paths are UTF-8
archive paths; the readers and archive/output streams must remain alive during
the call. The archive must start at offset zero and be seekable: creation
requires an initially empty writable archive (not append mode), and extraction
requires a readable archive. Use binary mode with file streams. Inputs and
extraction output need not be seekable. Creation does not capture filesystem
metadata automatically or deduplicate. Transfers are bounded to 64 KiB per C++
callback; the Rust implementation buffers compression blocks, not entire files.

An optional JSON object uses the C streaming options: creation accepts
`encoding_options` (including `block_size` and `compression_level`), `password`,
`aead`, and `encryption_scope`; extraction accepts `password`, `passwords`,
and `to`. Creation also accepts `directories`, `entries`, and `entry_metadata`
using the [C streaming schema](../czarlib/README.md#streaming). For example:

```cpp
auto options = R"({"encoding_options":{"block_size":65536},"password":"secret","aead":"aes-256-gcm","encryption_scope":"header-and-data"})";
```

Streaming creation requires a nonzero block size from 64 KiB through 32 MiB;
see the [`czarlib` guide](../czarlib/README.md) for all option values and
password semantics. Calls return normally on success; extraction returns the
number of bytes written. Invalid arguments throw `std::invalid_argument` and
operation, stream, and seek failures throw `std::runtime_error`. C++ exceptions
never cross the C callback boundary. An error can leave partial output: discard
it or stage it before publishing. The caller owns, flushes, and closes all
streams; flush errors are the caller's responsibility. Paths and JSON cannot
contain embedded NUL bytes.

Build and run the complete streaming example and focused native test from the
repository root:

```sh
cargo build -p cxxzarlib
c++ -std=c++14 -Wall -Wextra -Werror \
  -I bindings/cxxzarlib/include bindings/cxxzarlib/examples/stream.cpp \
  target/debug/libcxxzarlib.a -ldl -lpthread -lm -o bindings/cxxzarlib/stream-example
./bindings/cxxzarlib/stream-example
c++ -std=c++14 -Wall -Wextra -Werror \
  -I bindings/cxxzarlib/include bindings/cxxzarlib/tests/test_stream.cpp \
  target/debug/libcxxzarlib.a -ldl -lpthread -lm -o bindings/cxxzarlib/stream-test
./bindings/cxxzarlib/stream-test
BRIDGE_INCLUDE=$(find target/debug/build/cxxzarlib-* \
  -path '*/out/cxxbridge/include' -type d -print -quit)
CXX_INCLUDE=$(find "$HOME/.cargo/registry/src" \
  -path '*/cxx-*/include' -type d -print -quit)
c++ -std=c++14 -Wall -Wextra -Werror \
  -I bindings/cxxzarlib/include -I "$BRIDGE_INCLUDE" -I "$CXX_INCLUDE" \
  bindings/cxxzarlib/tests/test_stream_bridge.cpp target/debug/libcxxzarlib.a \
  -ldl -lpthread -lm -o bindings/cxxzarlib/stream-bridge-test
./bindings/cxxzarlib/stream-bridge-test
```

`examples/stream.cpp` is a runnable version of the snippet. The existing
`execute_json` API and its build instructions remain unchanged.
