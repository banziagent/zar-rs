# czarlib C API reference

`czarlib` exposes the Rust archive library through a C ABI. This page indexes
the exported functions and their calling conventions. The
[package README](./README.md) contains build instructions, operation request
schemas, examples, and detailed streaming and ownership notes.

## JSON operation dispatcher

```c
int czarlib_execute_json(
    const char *operation,
    const char *request_json,
    char **response_json,
    char **error_message);
```

`operation` is a UTF-8 operation name and `request_json` is a UTF-8 JSON
object. Success returns `0` and sets `response_json`; request or archive errors
return `1` and set `error_message`; invalid pointers or output allocation
failures return `2`; a caught Rust panic returns `3`. Output slots are
initialized to `NULL`. Release every returned string with
`czarlib_string_free`, including error strings.

The dispatcher supports the archive operations documented in the
[operation schema](./README.md#c-abi-and-error-handling): create, add, remove,
rename, overlay, metadata, commit details, join, undo, commit removal and
encryption transforms, check, info, cross-commit references, list, diff, grep,
extract, in-memory extract, and export (when built with `archive-export`).
Bounded `*_bytes` operations use the same JSON dispatcher and their required
limits are documented in the README.

```c
char *response = NULL;
char *error = NULL;
int status = czarlib_execute_json(
    "list_archive", "{\"archive\":\"backup.zar\"}", &response, &error);
if (status == 0) {
    /* Parse or copy response before releasing it. */
    czarlib_string_free(response);
} else {
    /* Handle error, then release it. */
    czarlib_string_free(error);
}
```

`czarlib_execute_json_with_callbacks` has the same parameters plus a
`czarlib_progress_callbacks` pointer. It supports synchronous progress,
cooperative cancellation, and extraction overwrite confirmation for the
operations listed in the header. Native worker-thread callbacks must be
thread-safe, must not unwind across the C ABI, and must remain valid for the
whole call. Cancellation and callback failures do not roll back partial output.

JSON passwords may be UTF-8 strings or arrays of byte values `0..255`.
Requests containing passwords are plaintext credentials: do not log them.

## Typed archive operations

- `czarlib_remove_archive_commits` removes a set of commit IDs and returns
  `replay_validated`; the optional output path preserves the source. Passwords
  are byte slices, so embedded NUL and non-UTF-8 bytes are supported.
- `czarlib_rename_archive_entries` appends a nonempty batch of canonical
  archive-relative renames, optionally against an overlay base. It accepts a
  default password, per-commit passwords, AEAD, and encryption scope.

Both functions return the same status classes as the JSON dispatcher. See the
[header](./include/czarlib.h) for exact structures, pointer ownership, null vs.
empty password behavior, and output requirements.

## Streaming archive functions

`czarlib_stream` adapts caller-owned read, write, and seek callbacks.
`czarlib_create_archive_from_readers` writes to an initially empty, seekable
archive from named readers. `czarlib_extract_single_file_to_writer` copies one
regular file from a seekable archive to a writer. Short reads and writes are
supported. Callers own, flush, and close all streams; failures may leave partial
output.

`czarlib_execute_reader_json` and its callback-enabled counterpart run bounded
`list`, `metadata`, `extract`, `commit_ids`, `resolve_name`, or `materialize`
operations directly on a caller-owned seekable archive stream. The source must
remain unchanged, and its position is not preserved.

## Compressed and recoverable transports

- `czarlib_compressed_stream_new`, `read`, `write`, `flush`, `block_id`, and
  `free` implement a stateful compressed/checksummed stream. Serialize calls on
  a handle. `free` does not flush or close the caller's transport. Block-ID
  resume is caller-coordinated and does not authenticate or encrypt data.
- `czarlib_send_recoverable_stream` and
  `czarlib_receive_recoverable_stream` use the distinct `ZARREC01` protocol.
  The connector returns fresh bidirectional connections and classifies
  retryable failures using `czarlib_recovery_status`. The caller must
  authenticate the peer and configure timeouts.

For exact callback typedefs, status codes, and lifecycle contracts, consult
[`include/czarlib.h`](./include/czarlib.h) and the
[streaming guide](../../doc/streaming.md).
