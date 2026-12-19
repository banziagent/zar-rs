#ifndef CZARLIB_H
#define CZARLIB_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/*
 * Run a ZAR archive operation using a UTF-8 JSON object as input.
 *
 * Supported operation names:
 *   create_archive, add_archive, remove_archive, rename_archive_entries,
 *   create_overlay_archive, save_overlay_archive, read_custom_metadata,
 *   update_custom_metadata, update_commit_details, join_archive, undo_archive, remove_archive_commits,
 *   encrypt_archive_commits, change_encryption_for_commits, decrypt_archive_commits, check_archive,
 *   info_archive, cross_commit_references, list_archive, diff_archive, grep_archive, extract_archive,
 *   extract_archive_to_memory, export_archive (when built with archive-export)
 *
 * Returns 0 on success and stores an allocated JSON response in response_json.
 * Returns 1 for an operation/request error and stores the message in
 * error_message. Returns 2 for invalid pointers or an output allocation error,
 * and 3 if a Rust panic is caught. The two output slots are initialized to
 * NULL. Release any returned string with czarlib_string_free().
 *
 * read_custom_metadata accepts {"archive":"..."} and returns an object whose
 * values are strings, signed integers, or finite numbers. update_custom_metadata
 * accepts {"archive":"...","set":{"key":"value"},"remove":["key"]} and
 * returns JSON null. See README.md for details and C examples.
 */
int czarlib_execute_json(
    const char *operation,
    const char *request_json,
    char **response_json,
    char **error_message
);

enum czarlib_progress_event {
    CZARLIB_PROGRESS_MESSAGE = 0,
    CZARLIB_PROGRESS_ADVANCE = 1,
    CZARLIB_PROGRESS_TOTAL = 2,
    CZARLIB_PROGRESS_START_PHASE = 3,
    CZARLIB_PROGRESS_RESET_PHASE = 4,
    CZARLIB_PROGRESS_INPUT_SUMMARY = 5,
    CZARLIB_PROGRESS_EXTRACTION_SUMMARY = 6,
    CZARLIB_PROGRESS_WARNING = 7
};

enum czarlib_overwrite_decision {
    CZARLIB_OVERWRITE_YES = 0,
    CZARLIB_OVERWRITE_NO = 1,
    CZARLIB_OVERWRITE_ALWAYS = 2,
    CZARLIB_OVERWRITE_NEVER = 3,
    CZARLIB_OVERWRITE_ERROR = -1
};

typedef struct {
    void *context;
    int (*event)(void *context, uint32_t kind, const char *message, uint64_t value);
    int (*is_cancelled)(void *context);
    int (*confirm_overwrite)(void *context, const char *prompt);
} czarlib_progress_callbacks;

/*
 * Execute a progress-enabled operation. callbacks and its context remain
 * caller-owned and must remain valid and thread-safe throughout the call.
 * Callbacks may run concurrently on worker threads and must not unwind across
 * the ABI. Strings are UTF-8 and valid only during the callback.
 *
 * event returns zero on success, nonzero on failure. value contains the byte
 * amount for ADVANCE/TOTAL and the total for START_PHASE/RESET_PHASE. Units are
 * operation-dependent: typically bytes, but removal counts paths. Summary
 * messages contain JSON objects; other unused values/strings are zero/empty.
 * is_cancelled returns 0 to continue, 1 to cancel, or another value for error.
 * confirm_overwrite returns a czarlib_overwrite_decision, with negative values
 * indicating an error. Any callback pointer may be NULL; asking to overwrite
 * requires confirm_overwrite.
 *
 * Progress is supported for create_archive, add_archive, add_overlay,
 * remove_archive, remove_overlay_entries, combine_archives, join_archive,
 * check_archive, grep_archive, extract_archive, join_archive_bytes,
 * extract_archive_bytes, list_archive_bytes, read_custom_metadata_bytes,
 * list_commit_ids_bytes, resolve_commit_name_bytes, apply_selected_view_bytes,
 * remove_archive_bytes, rename_archive_bytes, update_custom_metadata_bytes,
 * remove_archive_commits_bytes, update_commit_details_bytes,
 * change_archive_encryption_bytes, and append_archive_bytes.
 *   export_archive is callback-enabled in archive-export builds.
 * For these bounded byte operations, ADVANCE counts actual archive bytes read,
 * including repeated reads; overwrite callbacks are rejected. Other operations
 * return an error rather than silently ignoring callbacks. Cancellation is cooperative;
 * extraction and callback failures may leave partial output. A late callback
 * failure may be reported after an operation has already changed its output.
 * Return codes and output ownership follow czarlib_execute_json.
 */
int czarlib_execute_json_with_callbacks(
    const char *operation, const char *request_json,
    const czarlib_progress_callbacks *callbacks,
    char **response_json, char **error_message);

typedef struct {
    const unsigned char *data;
    size_t length;
} czarlib_bytes;

typedef struct {
    const char *commit;
    czarlib_bytes password;
} czarlib_commit_password;

/*
 * Remove selected commit IDs. archive, commit IDs, and optional output are
 * UTF-8 strings. NULL output replaces the source archive. A NULL default
 * password means absent; a non-NULL pointer with length zero is an empty
 * password. Each per-commit password must have non-NULL data even when empty.
 * The arrays may be NULL only if their respective counts are zero.
 * Password bytes can contain NUL and need not be UTF-8; they remain caller-owned.
 *
 * replay_validated and error_message are required writable, non-aliasing
 * slots. Both are initialized to zero/NULL. replay_validated is 1 only when
 * all retained headers were replayed. On error, return codes and error ownership
 * match czarlib_execute_json.
 */
int czarlib_remove_archive_commits(
    const char *archive, const char *const *commits, size_t commit_count,
    const char *output, const czarlib_bytes *default_password,
    const czarlib_commit_password *passwords, size_t password_count,
    int *replay_validated, char **error_message);

typedef struct {
    const char *from;
    const char *to;
} czarlib_archive_rename;

/*
 * Rename or move entries in one commit. Paths are canonical UTF-8 archive
 * paths. base is NULL for a normal archive or names the base of an overlay.
 * The array must be nonempty. password, when non-NULL, is both the default
 * history password and the new commit encryption password. Per-commit
 * passwords override the default for history only. Password buffers and array
 * ownership follow czarlib_remove_archive_commits. NULL aead/scope select
 * "aes-256-gcm"/"header-and-data"; other supported values are documented in
 * README.md. All inputs are caller-owned and retained only during the call.
 *
 * error_message is a required writable, non-aliasing slot initialized to NULL.
 * Return codes and error ownership match czarlib_execute_json.
 */
int czarlib_rename_archive_entries(
    const char *archive, const czarlib_archive_rename *renames, size_t rename_count,
    const char *base, const czarlib_bytes *password,
    const czarlib_commit_password *passwords, size_t password_count,
    const char *aead, const char *scope, char **error_message);

typedef int (*czarlib_read_callback)(void *context, unsigned char *buffer,
                                     size_t capacity, size_t *count);
typedef int (*czarlib_write_callback)(void *context, const unsigned char *buffer,
                                      size_t length, size_t *count);
typedef int (*czarlib_seek_callback)(void *context, int32_t origin,
                                     int64_t offset, uint64_t *position);

typedef struct {
    void *context;
    czarlib_read_callback read;
    czarlib_write_callback write;
    czarlib_seek_callback seek;
} czarlib_stream;

typedef struct {
    const char *path;
    czarlib_stream stream;
} czarlib_stream_input;

/*
 * Synchronous streaming operations. Pointers and callbacks are never retained.
 * The archive must initially be empty for creation and support write+seek; each
 * input requires read. Extraction requires archive read+seek and output write.
 * Paths and options_json are UTF-8; options_json must be a JSON object.
 * inputs may be NULL only if input_count is zero. written is initialized to zero.
 *
 * Callbacks return zero for success, nonzero for failure; read/write set count
 * to at most the supplied capacity/length. Short transfers are allowed; zero
 * read means EOF, while a zero write makes no progress and fails the operation.
 * Seek origins 0, 1, 2 mean start, current, end; position is the resulting
 * absolute offset, at most INT64_MAX. Callbacks must not unwind across the ABI.
 *
 * Returns 0 on success, 1 for request/operation/callback errors, 2 for invalid
 * pointers or callbacks or error allocation failure, and 3 for a caught Rust
 * panic. error_message is a required writable slot, initialized to NULL and
 * freed with czarlib_string_free. On failure destinations may contain partial
 * data; callers own and must flush/close their streams.
 * Creation options may include directories, entries, and entry_metadata;
 * their JSON schema is documented in the streaming section of README.md.
 */
int czarlib_create_archive_from_readers(const czarlib_stream *archive,
    const czarlib_stream_input *inputs, size_t input_count,
    const char *options_json, char **error_message);
int czarlib_extract_single_file_to_writer(const czarlib_stream *archive,
    const char *path, const czarlib_stream *output, const char *options_json,
    uint64_t *written, char **error_message);

/*
 * Bounded read+seek archive operations: operation is "list", "metadata",
 * "extract", "commit_ids", "resolve_name", or "materialize". options_json
 * uses the corresponding *_bytes options, without
 * archive_bytes; extract requires max_total_size. The source must not change
 * during the call, and its position is not preserved. JSON parsing and output
 * serialization allocations are not bounded by the archive limits. Results
 * and errors are freed with czarlib_string_free. Return codes and callback
 * requirements match the streaming operations above.
 */
int czarlib_execute_reader_json(const czarlib_stream *archive, const char *operation,
    const char *options_json, char **response_json, char **error_message);

/*
 * As above, with optional progress and cancellation callbacks. ADVANCE counts
 * bytes read, including repeated reads; no total is implied. Cancellation is
 * checked at stream I/O boundaries and cannot interrupt CPU-bound work.
 * confirm_overwrite is unsupported. Callbacks run synchronously on the calling
 * thread and follow the ownership and error rules of czarlib_progress_callbacks.
 */
int czarlib_execute_reader_json_with_callbacks(const czarlib_stream *archive,
    const char *operation, const char *options_json,
    const czarlib_progress_callbacks *callbacks, char **response_json, char **error_message);

typedef struct czarlib_compressed_stream czarlib_compressed_stream;
typedef int (*czarlib_flush_callback)(void *context);
typedef struct {
    uint8_t stream_id[16];
    uint32_t block_index;
} czarlib_stream_block_id;

/*
 * Stateful compressed transport. The stream callbacks and context are retained
 * until free; the caller owns them and must keep them valid. At least one of
 * read/write is required; write also requires flush. Callbacks must not unwind
 * or reenter the same handle. Calls on one handle must be externally serialized.
 * The seek callback is unused.
 *
 * Set legacy to 1 for the older format (no block IDs); otherwise set it to 0.
 * Optional next_write and next_read IDs resume identified streams at block
 * boundaries. They must be NULL for legacy streams. Resume does not reconnect,
 * acknowledge, or replay data; callers must coordinate and replay identical
 * blocks themselves.
 *
 * Read and write may transfer fewer bytes than requested; a zero read is EOF.
 * Flush emits buffered data and invokes the underlying flush callback. Free
 * does not flush, close, or free the caller's transport and discards buffered
 * data. Explicitly flush before free. Decoded but unread bytes are discarded.
 * Block IDs are returned via present=0 or present=1 plus id; last_read is set
 * only after the whole block is delivered. Checksums do not authenticate or
 * encrypt data. Returns/status/error ownership follow the streaming operations
 * above; all output slots must be non-NULL and non-aliasing.
 */
int czarlib_compressed_stream_new(const czarlib_stream *transport,
    czarlib_flush_callback flush, int legacy,
    const czarlib_stream_block_id *next_write, const czarlib_stream_block_id *next_read,
    czarlib_compressed_stream **result, char **error_message);
int czarlib_compressed_stream_read(czarlib_compressed_stream *stream,
    unsigned char *buffer, size_t capacity, size_t *count, char **error_message);
int czarlib_compressed_stream_write(czarlib_compressed_stream *stream,
    const unsigned char *buffer, size_t length, size_t *count, char **error_message);
int czarlib_compressed_stream_flush(czarlib_compressed_stream *stream, char **error_message);
/* which: 0=last written, 1=last read, 2=next write */
int czarlib_compressed_stream_block_id(const czarlib_compressed_stream *stream,
    int which, czarlib_stream_block_id *id, int *present, char **error_message);
/* NULL is accepted. */
void czarlib_compressed_stream_free(czarlib_compressed_stream *stream);

/* Statuses for recovery connector and connection I/O callbacks only. */
enum czarlib_recovery_status {
    CZARLIB_RECOVERY_OK = 0,
    CZARLIB_RECOVERY_ERROR = 1,
    CZARLIB_RECOVERY_UNEXPECTED_EOF = 2,
    CZARLIB_RECOVERY_BROKEN_PIPE = 3,
    CZARLIB_RECOVERY_CONNECTION_ABORTED = 4,
    CZARLIB_RECOVERY_CONNECTION_RESET = 5,
    CZARLIB_RECOVERY_CONNECTION_REFUSED = 6,
    CZARLIB_RECOVERY_NOT_CONNECTED = 7,
    CZARLIB_RECOVERY_TIMED_OUT = 8,
    CZARLIB_RECOVERY_WOULD_BLOCK = 9
};

typedef void (*czarlib_release_callback)(void *context);
typedef struct {
    czarlib_stream stream;
    czarlib_flush_callback flush;
    czarlib_release_callback release;
} czarlib_recovery_connection;
typedef int (*czarlib_recovery_connect_callback)(
    void *context, czarlib_recovery_connection *connection);

/*
 * Automatic recoverable transfer over the ZARREC01 protocol, which is not
 * compatible with czarlib_compressed_stream. Source needs read; destination
 * needs write. The connector is called for the initial connection and again
 * on retry, returning a fresh bidirectional stream with read, write, flush and
 * release callbacks. When release is provided, a successful connection is
 * released exactly once before reconnecting or returning, even if another
 * callback is missing. Without release, the connector must reclaim its context.
 * The release callback cannot report errors and must not unwind. On connector
 * failure the connector owns cleanup of any resources it created. On success
 * the connection context stays valid until release; seek is unused.
 *
 * Connector/read/write/flush use the recovery status constants above; values
 * 2-9 are retryable, and all other nonzero statuses are fatal. EOF returned as
 * a successful zero-length read is also retryable. Source and destination use
 * the normal stream status contract and errors are never retried. Short I/O
 * is supported. max_reconnects is a total retry limit after the first attempt;
 * reconnect_delay_ms is the delay before each retry. Callbacks are synchronous
 * and must not unwind. Other pointers and contexts remain caller-owned; the
 * source/destination are not flushed or closed. A failure may leave partial
 * output; acknowledge means written, not durable, and losing the final
 * acknowledgement leaves completion uncertain. Connector implementations must
 * authenticate the same peer each time and set timeouts. Checksums do not
 * encrypt or authenticate. State exists only for this call.
 *
 * Returns/status/error ownership follow the streaming operations above.
 */
int czarlib_send_recoverable_stream(const czarlib_stream *source,
    void *connector_context, czarlib_recovery_connect_callback connector,
    size_t max_reconnects, uint64_t reconnect_delay_ms, char **error_message);
int czarlib_receive_recoverable_stream(const czarlib_stream *destination,
    void *connector_context, czarlib_recovery_connect_callback connector,
    size_t max_reconnects, uint64_t reconnect_delay_ms, char **error_message);

/* Free a returned error or JSON response. NULL is accepted. */
void czarlib_string_free(char *value);

#ifdef __cplusplus
}
#endif

#endif
