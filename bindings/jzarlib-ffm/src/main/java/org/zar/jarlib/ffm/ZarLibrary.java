package org.zar.jarlib.ffm;

import java.lang.foreign.Arena;
import java.lang.foreign.AddressLayout;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.IOException;
import java.nio.channels.SeekableByteChannel;
import java.nio.file.Path;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;

/** Java 25+ FFM binding to the czarlib JSON operation API. */
public final class ZarLibrary {
    public enum ProgressEvent {
        MESSAGE, ADVANCE, TOTAL, START_PHASE, RESET_PHASE, INPUT_SUMMARY, EXTRACTION_SUMMARY, WARNING
    }

    public enum OverwriteDecision { YES, NO, ALWAYS, NEVER }

    @FunctionalInterface
    public interface ProgressCallback {
        void onProgress(ProgressEvent event, String message, long value) throws Exception;
    }

    @FunctionalInterface
    public interface CancellationCallback {
        boolean isCancelled() throws Exception;
    }

    @FunctionalInterface
    public interface OverwriteCallback {
        OverwriteDecision confirm(String prompt) throws Exception;
    }

    /** Callbacks may run concurrently on native worker threads; any callback may be null. */
    public record ArchiveCallbacks(ProgressCallback onProgress, CancellationCallback isCancelled,
            OverwriteCallback confirmOverwrite) {}

    private static final AddressLayout ADDRESS = ValueLayout.ADDRESS;
    private static final Linker LINKER = Linker.nativeLinker();
    private static final Arena LIBRARY_ARENA = Arena.ofShared();
    private static final SymbolLookup SYMBOLS = loadLibrary();
    private static final MethodHandle EXECUTE = downcall(
            "czarlib_execute_json",
            FunctionDescriptor.of(ValueLayout.JAVA_INT, ADDRESS, ADDRESS, ADDRESS, ADDRESS));
    private static final MethodHandle FREE = downcall(
            "czarlib_string_free",
            FunctionDescriptor.ofVoid(ADDRESS));

    private ZarLibrary() {}

    private static SymbolLookup loadLibrary() {
        String configured = System.getProperty("zar.library");
        Path library = configured == null || configured.isBlank()
            ? Path.of("..", "..", "target", "release", System.mapLibraryName("czarlib"))
                        .toAbsolutePath()
                : Path.of(configured).toAbsolutePath();
        return SymbolLookup.libraryLookup(library, LIBRARY_ARENA);
    }

    static MethodHandle downcall(String symbol, FunctionDescriptor descriptor) {
        MemorySegment address = SYMBOLS.find(symbol)
                .orElseThrow(() -> new ExceptionInInitializerError(
                        "missing czarlib symbol: " + symbol));
        return LINKER.downcallHandle(address, descriptor);
    }

    static void freeString(MemorySegment string) throws Throwable {
        FREE.invokeExact(string);
    }

    /** A named archive entry read incrementally from a caller-owned stream. */
    public record StreamInput(String path, InputStream stream) {
        public StreamInput {
            Objects.requireNonNull(path, "path");
            Objects.requireNonNull(stream, "stream");
        }
    }

    /**
     * Creates an archive in a seekable read/write channel from incremental inputs.
     * The channel must be empty and positioned at zero. Resources remain caller-owned.
     * Options may be null or a JSON object accepted by czarlib.
     */
    public static void createArchiveFromReaders(SeekableByteChannel archive,
            List<StreamInput> inputs, String optionsJson) throws ZarException {
        StreamSupport.create(archive, inputs, optionsJson);
    }

    /**
     * Extracts one entry into a caller-owned output stream and returns its byte count.
     * The archive channel must be readable and seekable. No resource is closed or flushed.
     */
    public static long extractSingleFileToWriter(SeekableByteChannel archive, String path,
            OutputStream output, String optionsJson) throws ZarException {
        return StreamSupport.extract(archive, path, output, optionsJson);
    }

    /** Bounded archive operations on an unchanged, caller-owned channel.
     * The channel position is not preserved; extraction requires max_total_size. */
    public static String inspectArchiveStream(SeekableByteChannel archive, String operation,
            String optionsJson) throws ZarException {
        return StreamSupport.inspect(archive, operation, optionsJson);
    }

    /** Reports archive bytes read, including repeated reads; cancellation is cooperative at I/O boundaries. */
    public static String inspectArchiveStream(SeekableByteChannel archive, String operation,
            String optionsJson, ArchiveCallbacks callbacks) throws ZarException {
        return StreamSupport.inspect(archive, operation, optionsJson, callbacks);
    }

    /** A fresh bidirectional connection, owned and closed by the recovery operation. */
    public interface RecoveryConnection extends AutoCloseable {
        InputStream input();
        OutputStream output();
        @Override void close() throws IOException;
    }

    @FunctionalInterface
    public interface RecoveryConnector {
        RecoveryConnection connect() throws IOException;
    }

    public record StreamRecoveryOptions(int maxReconnects, long reconnectDelayMillis) {
        public StreamRecoveryOptions {
            if (maxReconnects < 0 || reconnectDelayMillis < 0)
                throw new IllegalArgumentException("recovery options must be nonnegative");
        }

        public static StreamRecoveryOptions defaults() {
            return new StreamRecoveryOptions(3, 100);
        }
    }

    /** Explicitly identifies a retryable connector or transport failure. */
    public enum RecoveryErrorKind {
        UNEXPECTED_EOF, BROKEN_PIPE, CONNECTION_ABORTED, CONNECTION_RESET,
        CONNECTION_REFUSED, NOT_CONNECTED, TIMED_OUT, WOULD_BLOCK
    }

    public static final class RecoveryException extends IOException {
        private final RecoveryErrorKind kind;

        public RecoveryException(RecoveryErrorKind kind, String message) {
            super(message);
            this.kind = Objects.requireNonNull(kind, "kind");
        }

        public RecoveryException(RecoveryErrorKind kind, String message, Throwable cause) {
            super(message, cause);
            this.kind = Objects.requireNonNull(kind, "kind");
        }

        public RecoveryErrorKind kind() { return kind; }
    }

    /** Sends without closing the source; each connection is closed by the operation. */
    public static void sendRecoverableStream(InputStream source, RecoveryConnector connector,
            StreamRecoveryOptions options) throws IOException, ZarException {
        RecoveryStreamSupport.transfer(Objects.requireNonNull(source, "source"), null, connector, options);
    }

    public static void sendRecoverableStream(InputStream source, RecoveryConnector connector)
            throws IOException, ZarException {
        sendRecoverableStream(source, connector, StreamRecoveryOptions.defaults());
    }

    /** Receives without flushing or closing the destination. */
    public static void receiveRecoverableStream(OutputStream destination, RecoveryConnector connector,
            StreamRecoveryOptions options) throws IOException, ZarException {
        RecoveryStreamSupport.transfer(null, Objects.requireNonNull(destination, "destination"), connector, options);
    }

    public static void receiveRecoverableStream(OutputStream destination, RecoveryConnector connector)
            throws IOException, ZarException {
        receiveRecoverableStream(destination, connector, StreamRecoveryOptions.defaults());
    }

    /** A transport-direction identifier and its unsigned 32-bit block index. */
    public record StreamBlockId(UUID streamId, long blockIndex) {
        public StreamBlockId {
            Objects.requireNonNull(streamId, "streamId");
            if (blockIndex < 0 || blockIndex > 0xffff_ffffL)
                throw new IllegalArgumentException("blockIndex must fit in an unsigned 32-bit integer");
        }
    }

    /**
     * Compressed transport over caller-owned streams. Close does not flush or close them.
     * Calls are serialized and callbacks must not reenter this object.
     */
    public static final class CompressedStream implements AutoCloseable {
        private final CompressedStreamSupport support;
        private final boolean readable;
        private final boolean writable;

        public CompressedStream(InputStream input, OutputStream output) throws ZarException {
            this(input, output, false, null, null);
        }

        public CompressedStream(InputStream input, OutputStream output, boolean legacy,
                StreamBlockId nextWrite, StreamBlockId nextRead) throws ZarException {
            support = new CompressedStreamSupport(input, output, legacy, nextWrite, nextRead);
            readable = input != null;
            writable = output != null;
        }

        /** Reads bytes, returning -1 at EOF, or 0 for an empty request. */
        public int read(byte[] bytes, int offset, int length) throws IOException, ZarException {
            return support.read(bytes, offset, length);
        }

        /** Writes all bytes or throws; failures may leave partial transport output. */
        public void write(byte[] bytes, int offset, int length) throws IOException, ZarException {
            support.write(bytes, offset, length);
        }

        public void flush() throws IOException, ZarException { support.flush(); }
        public StreamBlockId lastWrittenBlock() throws IOException, ZarException { return support.blockId(0); }
        public StreamBlockId lastReadBlock() throws IOException, ZarException { return support.blockId(1); }
        public StreamBlockId nextWriteBlock() throws IOException, ZarException { return support.blockId(2); }

        /** Returns an input view whose close also closes this wrapper. */
        public InputStream inputStream() {
            if (!readable) throw new IllegalStateException("transport is not readable");
            return new InputStream() {
                @Override public int read() throws IOException {
                    byte[] value = new byte[1];
                    return read(value, 0, 1) < 0 ? -1 : Byte.toUnsignedInt(value[0]);
                }
                @Override public int read(byte[] bytes, int offset, int length) throws IOException {
                    try { return CompressedStream.this.read(bytes, offset, length); }
                    catch (ZarException e) { throw new IOException("compressed stream read failed", e); }
                }
                @Override public void close() throws IOException { CompressedStream.this.close(); }
            };
        }

        /** Returns an output view whose close also closes this wrapper, without flushing it. */
        public OutputStream outputStream() {
            if (!writable) throw new IllegalStateException("transport is not writable");
            return new OutputStream() {
                @Override public void write(int value) throws IOException {
                    write(new byte[] {(byte) value}, 0, 1);
                }
                @Override public void write(byte[] bytes, int offset, int length) throws IOException {
                    try { CompressedStream.this.write(bytes, offset, length); }
                    catch (ZarException e) { throw new IOException("compressed stream write failed", e); }
                }
                @Override public void flush() throws IOException {
                    try { CompressedStream.this.flush(); }
                    catch (ZarException e) { throw new IOException("compressed stream flush failed", e); }
                }
                @Override public void close() throws IOException { CompressedStream.this.close(); }
            };
        }

        @Override public void close() throws IOException { support.close(); }
    }

    /**
     * Executes an operation with a JSON object request and returns its JSON
     * response. All operation names and fields match the czarlib C API.
     */
    public static String executeJson(String operation, String requestJson)
            throws ZarException {
        Objects.requireNonNull(operation, "operation");
        Objects.requireNonNull(requestJson, "requestJson");
        if (operation.isEmpty() || operation.indexOf('\0') >= 0
                || requestJson.indexOf('\0') >= 0) {
            throw new ZarException("operation and request must be non-empty C-compatible strings");
        }

        try (Arena arena = Arena.ofConfined()) {
            MemorySegment responseSlot = arena.allocate(ADDRESS);
            MemorySegment errorSlot = arena.allocate(ADDRESS);
            responseSlot.set(ADDRESS, 0, MemorySegment.NULL);
            errorSlot.set(ADDRESS, 0, MemorySegment.NULL);
            int status = (int) EXECUTE.invokeExact(
                    arena.allocateFrom(operation),
                    arena.allocateFrom(requestJson),
                    responseSlot,
                    errorSlot);
            MemorySegment response = responseSlot.get(ADDRESS, 0);
            MemorySegment error = errorSlot.get(ADDRESS, 0);
            try {
                if (status == 0) {
                    if (response.equals(MemorySegment.NULL)) {
                        throw new ZarException("czarlib returned success without a response");
                    }
                    return response.reinterpret(Long.MAX_VALUE).getString(0);
                }
                String message = error.equals(MemorySegment.NULL)
                        ? "czarlib operation failed without an error message"
                        : error.reinterpret(Long.MAX_VALUE).getString(0);
                throw new ZarException(switch (status) {
                    case 1 -> message;
                    case 2 -> "czarlib rejected its arguments or could not allocate output";
                    case 3 -> "czarlib caught a Rust panic: " + message;
                    default -> "czarlib returned unknown status " + status + ": " + message;
                });
            } finally {
                if (!response.equals(MemorySegment.NULL)) {
                    FREE.invokeExact(response);
                }
                if (!error.equals(MemorySegment.NULL)) {
                    FREE.invokeExact(error);
                }
            }
        } catch (ZarException exception) {
            throw exception;
        } catch (Throwable throwable) {
            throw new ZarException("FFM call to czarlib failed", throwable);
        }
    }

    /** Executes an operation with progress, cooperative cancellation and overwrite callbacks. */
    public static String executeJson(String operation, String requestJson, ArchiveCallbacks callbacks)
            throws ZarException {
        return ControlSupport.execute(operation, requestJson, callbacks);
    }

    public static String createArchive(String requestJson) throws ZarException {
        return executeJson("create_archive", requestJson);
    }

    public static String addArchive(String requestJson) throws ZarException {
        return executeJson("add_archive", requestJson);
    }

    public static String exportArchive(String requestJson) throws ZarException {
        return executeJson("export_archive", requestJson);
    }

    public static String addOverlay(String requestJson) throws ZarException {
        return executeJson("add_overlay", requestJson);
    }

    public static String createOverlayArchive(String requestJson) throws ZarException {
        return executeJson("create_overlay_archive", requestJson);
    }

    public static String saveOverlayArchive(String requestJson) throws ZarException {
        return executeJson("save_overlay_archive", requestJson);
    }

    public static String combineArchives(String requestJson) throws ZarException {
        return executeJson("combine_archives", requestJson);
    }

    public static String removeOverlayEntries(String requestJson) throws ZarException {
        return executeJson("remove_overlay_entries", requestJson);
    }

    public static String listArchiveWithOverlay(String requestJson) throws ZarException {
        return executeJson("list_archive_with_overlay", requestJson);
    }

    public static String readCustomMetadataWithOverlay(String requestJson) throws ZarException {
        return executeJson("read_custom_metadata_with_overlay", requestJson);
    }

    public static String updateOverlayCustomMetadata(String requestJson) throws ZarException {
        return executeJson("update_overlay_custom_metadata", requestJson);
    }

    public static String removeArchive(String requestJson) throws ZarException {
        return executeJson("remove_archive", requestJson);
    }

    /** A pair of canonical archive-relative paths. */
    public record ArchiveRename(String from, String to) {
        public ArchiveRename {
            Objects.requireNonNull(from, "from");
            Objects.requireNonNull(to, "to");
        }
    }

    /**
     * Moves entries in one commit, optionally against an overlay base.
     * A non-null password unlocks history and encrypts the new commit;
     * passwords overrides it for individual history commits. Passwords may
     * contain arbitrary bytes; callers own and must clear their arrays.
     */
    public static void renameArchiveEntries(Path archive, List<ArchiveRename> renames, Path base,
            byte[] password, Map<String, byte[]> passwords, String aead, String encryptionScope)
            throws ZarException {
        Objects.requireNonNull(archive, "archive");
        var pairs = List.copyOf(renames);
        var passwordEntries = Map.copyOf(passwords);
        var size = (ValueLayout) LINKER.canonicalLayouts().get("size_t");
        var renameLayout = MemoryLayout.structLayout(ADDRESS.withName("from"), ADDRESS.withName("to"));
        var bytesLayout = MemoryLayout.structLayout(ADDRESS.withName("data"), size.withName("length"));
        var entryLayout = MemoryLayout.structLayout(ADDRESS.withName("commit"), bytesLayout.withName("password"));
        long passwordOffset = entryLayout.byteOffset(MemoryLayout.PathElement.groupElement("password"));
        List<MemorySegment> secrets = new ArrayList<>();
        try (Arena arena = Arena.ofConfined()) {
            try {
                MemorySegment items = pairs.isEmpty() ? MemorySegment.NULL : arena.allocate(renameLayout, pairs.size());
                for (int i = 0; i < pairs.size(); i++) {
                    var item = items.asSlice(i * renameLayout.byteSize(), renameLayout.byteSize());
                    item.set(ADDRESS, 0, strictCString(arena, pairs.get(i).from()));
                    item.set(ADDRESS, ADDRESS.byteSize(), strictCString(arena, pairs.get(i).to()));
                }
                MemorySegment defaultPassword = password == null ? MemorySegment.NULL
                        : passwordBytes(arena, bytesLayout, size, password, secrets);
                MemorySegment entries = passwordEntries.isEmpty() ? MemorySegment.NULL
                        : arena.allocate(entryLayout, passwordEntries.size());
                int index = 0;
                for (var entry : passwordEntries.entrySet()) {
                    var item = entries.asSlice(index++ * entryLayout.byteSize(), entryLayout.byteSize());
                    item.set(ADDRESS, 0, strictCString(arena, entry.getKey()));
                    var value = passwordBytes(arena, bytesLayout, size, entry.getValue(), secrets);
                    MemorySegment.copy(value, 0, item, passwordOffset, bytesLayout.byteSize());
                }
                MemorySegment source = strictCString(arena, archive.toString());
                MemorySegment basePath = base == null ? MemorySegment.NULL : strictCString(arena, base.toString());
                MemorySegment aeadName = aead == null ? MemorySegment.NULL : strictCString(arena, aead);
                MemorySegment scopeName = encryptionScope == null ? MemorySegment.NULL
                        : strictCString(arena, encryptionScope);
                var errorSlot = arena.allocate(ADDRESS);
                var call = downcall("czarlib_rename_archive_entries", FunctionDescriptor.of(
                        ValueLayout.JAVA_INT, ADDRESS, ADDRESS, size, ADDRESS, ADDRESS,
                        ADDRESS, size, ADDRESS, ADDRESS, ADDRESS));
                int status = size.byteSize() == Long.BYTES
                        ? (int) call.invokeExact(source, items, (long) pairs.size(), basePath,
                                defaultPassword, entries, (long) passwordEntries.size(), aeadName, scopeName, errorSlot)
                        : (int) call.invokeExact(source, items, pairs.size(), basePath,
                                defaultPassword, entries, passwordEntries.size(), aeadName, scopeName, errorSlot);
                MemorySegment error = errorSlot.get(ADDRESS, 0);
                try {
                    if (status != 0) {
                        String message = error.equals(MemorySegment.NULL)
                                ? "czarlib rename failed with status " + status
                                : error.reinterpret(Long.MAX_VALUE).getString(0);
                        throw new ZarException(message);
                    }
                } finally {
                    if (!error.equals(MemorySegment.NULL)) FREE.invokeExact(error);
                }
            } finally {
                for (var secret : secrets) secret.fill((byte) 0);
            }
        } catch (ZarException e) {
            throw e;
        } catch (Throwable e) {
            throw new ZarException("FFM archive rename failed", e);
        }
    }

    public static String readCustomMetadata(String requestJson) throws ZarException {
        return executeJson("read_custom_metadata", requestJson);
    }

    public static String updateCustomMetadata(String requestJson) throws ZarException {
        return executeJson("update_custom_metadata", requestJson);
    }

    public static String joinArchive(String requestJson) throws ZarException {
        return executeJson("join_archive", requestJson);
    }

    public static String undoArchive(String requestJson) throws ZarException {
        return executeJson("undo_archive", requestJson);
    }

    /**
     * Removes selected commit IDs. A null output replaces the source archive.
     * Returns whether all retained headers were replay-validated. Passwords may
     * contain arbitrary bytes; callers own and must clear their own arrays.
     */
    public static boolean removeArchiveCommits(Path archive, List<String> commits, Path output,
            byte[] password, Map<String, byte[]> passwords) throws ZarException {
        Objects.requireNonNull(archive, "archive");
        var ids = List.copyOf(commits);
        var passwordEntries = Map.copyOf(passwords);
        var size = (ValueLayout) LINKER.canonicalLayouts().get("size_t");
        var bytesLayout = MemoryLayout.structLayout(ADDRESS.withName("data"), size.withName("length"));
        var entryLayout = MemoryLayout.structLayout(ADDRESS.withName("commit"), bytesLayout.withName("password"));
        long passwordOffset = entryLayout.byteOffset(MemoryLayout.PathElement.groupElement("password"));
        List<MemorySegment> secrets = new ArrayList<>();
        try (Arena arena = Arena.ofConfined()) {
            try {
                MemorySegment commitArray = ids.isEmpty() ? MemorySegment.NULL : arena.allocate(ADDRESS, ids.size());
                for (int i = 0; i < ids.size(); i++) {
                    commitArray.setAtIndex(ADDRESS, i, strictCString(arena, ids.get(i)));
                }
                MemorySegment defaultPassword = password == null ? MemorySegment.NULL
                        : passwordBytes(arena, bytesLayout, size, password, secrets);
                MemorySegment entries = passwordEntries.isEmpty() ? MemorySegment.NULL
                        : arena.allocate(entryLayout, passwordEntries.size());
                int index = 0;
                for (var entry : passwordEntries.entrySet()) {
                    var item = entries.asSlice(index++ * entryLayout.byteSize(), entryLayout.byteSize());
                    item.set(ADDRESS, 0, strictCString(arena, Objects.requireNonNull(entry.getKey())));
                    var value = passwordBytes(arena, bytesLayout, size,
                            Objects.requireNonNull(entry.getValue()), secrets);
                    MemorySegment.copy(value, 0, item, passwordOffset, bytesLayout.byteSize());
                }
                var result = arena.allocate(ValueLayout.JAVA_INT);
                var errorSlot = arena.allocate(ADDRESS);
                var call = downcall("czarlib_remove_archive_commits", FunctionDescriptor.of(
                        ValueLayout.JAVA_INT, ADDRESS, ADDRESS, size, ADDRESS, ADDRESS,
                        ADDRESS, size, ADDRESS, ADDRESS));
                var source = strictCString(arena, archive.toString());
                var destination = output == null ? MemorySegment.NULL : strictCString(arena, output.toString());
                int status = size.byteSize() == Long.BYTES
                        ? (int) call.invokeExact(source, commitArray, (long) ids.size(), destination,
                                defaultPassword, entries, (long) passwordEntries.size(), result, errorSlot)
                        : (int) call.invokeExact(source, commitArray, ids.size(), destination,
                                defaultPassword, entries, passwordEntries.size(), result, errorSlot);
                MemorySegment error = errorSlot.get(ADDRESS, 0);
                try {
                    if (status != 0) {
                        String message = error.equals(MemorySegment.NULL)
                                ? "czarlib failed with status " + status
                                : error.reinterpret(Long.MAX_VALUE).getString(0);
                        throw new ZarException(message);
                    }
                    return result.get(ValueLayout.JAVA_INT, 0) != 0;
                } finally {
                    if (!error.equals(MemorySegment.NULL)) FREE.invokeExact(error);
                }
            } finally {
                for (var secret : secrets) secret.fill((byte) 0);
            }
        } catch (ZarException e) {
            throw e;
        } catch (Throwable e) {
            throw new ZarException("FFM commit removal failed", e);
        }
    }

    private static MemorySegment strictCString(Arena arena, String value) throws ZarException {
        if (value.indexOf('\0') >= 0 || !StandardCharsets.UTF_8.newEncoder().canEncode(value)) {
            throw new ZarException("string contains NUL or invalid Unicode");
        }
        return arena.allocateFrom(value);
    }

    private static MemorySegment passwordBytes(Arena arena, MemoryLayout layout, ValueLayout size,
            byte[] password, List<MemorySegment> secrets) {
        var buffer = arena.allocate(Math.max(password.length, 1));
        secrets.add(buffer);
        MemorySegment.copy(MemorySegment.ofArray(password), 0, buffer, 0, password.length);
        var result = arena.allocate(layout);
        result.set(ADDRESS, 0, buffer);
        if (size.byteSize() == Long.BYTES) result.set(ValueLayout.JAVA_LONG, ADDRESS.byteSize(), password.length);
        else result.set(ValueLayout.JAVA_INT, ADDRESS.byteSize(), password.length);
        return result;
    }

    public static String encryptArchiveCommits(String requestJson) throws ZarException {
        return executeJson("encrypt_archive_commits", requestJson);
    }

    public static String changeEncryptionForCommits(String requestJson) throws ZarException {
        return executeJson("change_encryption_for_commits", requestJson);
    }

    public static String decryptArchiveCommits(String requestJson) throws ZarException {
        return executeJson("decrypt_archive_commits", requestJson);
    }

    public static String checkArchive(String requestJson) throws ZarException {
        return executeJson("check_archive", requestJson);
    }

    public static String infoArchive(String requestJson) throws ZarException {
        return executeJson("info_archive", requestJson);
    }

    public static String crossCommitReferences(String requestJson) throws ZarException {
        return executeJson("cross_commit_references", requestJson);
    }

    public static String listArchive(String requestJson) throws ZarException {
        return executeJson("list_archive", requestJson);
    }

    public static String diffArchive(String requestJson) throws ZarException {
        return executeJson("diff_archive", requestJson);
    }

    public static String updateCommitDetails(String requestJson) throws ZarException {
        return executeJson("update_commit_details", requestJson);
    }

    public static String grepArchive(String requestJson) throws ZarException {
        return executeJson("grep_archive", requestJson);
    }

    public static String extractArchive(String requestJson) throws ZarException {
        return executeJson("extract_archive", requestJson);
    }

    public static String extractArchiveToMemory(String requestJson) throws ZarException {
        return executeJson("extract_archive_to_memory", requestJson);
    }
}
