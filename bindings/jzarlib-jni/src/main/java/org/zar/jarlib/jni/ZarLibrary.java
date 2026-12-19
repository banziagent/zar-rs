package org.zar.jarlib.jni;

import java.io.IOException;
import java.io.EOFException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.ref.Cleaner;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.charset.CharacterCodingException;
import java.nio.channels.SeekableByteChannel;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.net.SocketTimeoutException;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicReference;

/** JNI binding to the czarlib archive APIs. */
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

    static {
        String configured = System.getProperty("zar.jni.library");
        if (configured != null && !configured.isBlank()) {
            System.load(Paths.get(configured).toAbsolutePath().normalize().toString());
        } else if ("Dalvik".equals(System.getProperty("java.vm.name"))) {
            System.loadLibrary("zarlib_jni");
        } else {
            String library = "target/native/" + System.mapLibraryName("zarlib_jni");
            System.load(Paths.get(library).toAbsolutePath().normalize().toString());
        }
    }

    private ZarLibrary() {}

    private static native String[] executeNative(byte[] operation, byte[] requestJson);
    private static native String[] executeWithCallbacksNative(byte[] operation, byte[] requestJson,
            CallbackBridge callbacks, boolean progress, boolean cancellation, boolean overwrite);
    private static native String removeCommitsNative(byte[] archive, byte[][] commits, byte[] output,
            byte[] password, byte[][] passwordCommits, byte[][] passwords, int[] validated);
    private static native String renameEntriesNative(byte[] archive, byte[][] from, byte[][] to,
            byte[] base, byte[] password, byte[][] passwordCommits, byte[][] passwords,
            byte[] aead, byte[] encryptionScope);

    private static native String createFromReadersNative(
            StreamBridge archive, byte[][] paths, StreamBridge[] inputs, byte[] options);
    private static native String extractToWriterNative(
            StreamBridge archive, byte[] path, StreamBridge output, byte[] options, long[] written);
    private static native String[] inspectReaderNative(
            StreamBridge archive, byte[] operation, byte[] options,
            CallbackBridge callbacks, boolean progress, boolean cancellation);
    private static native long compressedNewNative(boolean read, boolean write, boolean legacy,
            byte[] nextWrite, byte[] nextRead) throws ZarException;
    private static native int compressedReadNative(long handle, StreamBridge bridge,
            byte[] bytes, int offset, int length) throws IOException, ZarException;
    private static native int compressedWriteNative(long handle, StreamBridge bridge,
            byte[] bytes, int offset, int length) throws IOException, ZarException;
    private static native void compressedFlushNative(long handle, StreamBridge bridge) throws IOException, ZarException;
    private static native byte[] compressedBlockIdNative(long handle, int which) throws ZarException;
    private static native void compressedFreeNative(long handle);
    private static native String recoverableNative(StreamBridge endpoint, RecoveryBridge recovery,
            boolean sending, int maxReconnects, long delayMillis) throws IOException;

    /** A regular file to archive; its stream is consumed but not closed. */
    public record StreamInput(String path, InputStream input) {
        public StreamInput {
            Objects.requireNonNull(path, "path");
            Objects.requireNonNull(input, "input");
        }
    }

    /**
     * Creates an archive in an empty, seekable channel from regular-file streams.
     * The channel must support reading, writing and seeking. No resource is closed or flushed.
     * On failure the destination may contain a partial archive.
     */
    public static void createArchiveFromReaders(SeekableByteChannel archive,
            List<StreamInput> inputs, String optionsJson) throws IOException, ZarException {
        Objects.requireNonNull(archive, "archive");
        Objects.requireNonNull(inputs, "inputs");
        byte[][] paths = new byte[inputs.size()][];
        StreamBridge[] streams = new StreamBridge[inputs.size()];
        for (int i = 0; i < inputs.size(); i++) {
            StreamInput input = Objects.requireNonNull(inputs.get(i), "input");
            paths[i] = cString(input.path(), "path");
            streams[i] = new StreamBridge(input.input());
        }
        String error = createFromReadersNative(new StreamBridge(archive), paths, streams,
                cString(optionsJson, "optionsJson"));
        if (error != null) throw new ZarException(error);
    }

    /**
     * Extracts one archived file to a stream and returns its byte count.
     * The archive must be readable and seekable. No resource is closed or flushed.
     * On failure the output may contain partial data.
     */
    public static long extractSingleFileToWriter(SeekableByteChannel archive, String path,
            OutputStream output, String optionsJson) throws IOException, ZarException {
        Objects.requireNonNull(archive, "archive");
        Objects.requireNonNull(output, "output");
        long[] written = new long[1];
        String error = extractToWriterNative(new StreamBridge(archive), cString(path, "path"),
                new StreamBridge(output), cString(optionsJson, "optionsJson"), written);
        if (error != null) throw new ZarException(error);
        return written[0];
    }

    /** Bounded archive operations on an unchanged, caller-owned channel.
     * The channel position is not preserved; extraction requires max_total_size. */
    public static String inspectArchiveStream(SeekableByteChannel archive, String operation,
            String optionsJson) throws IOException, ZarException {
        return inspectArchiveStream(archive, operation, optionsJson, null);
    }

    /** Reports archive bytes read, including repeated reads; cancellation is cooperative at I/O boundaries. */
    public static String inspectArchiveStream(SeekableByteChannel archive, String operation,
            String optionsJson, ArchiveCallbacks callbacks) throws IOException, ZarException {
        Objects.requireNonNull(archive, "archive");
        if (callbacks != null && callbacks.confirmOverwrite() != null)
            throw new IllegalArgumentException("overwrite callbacks are not supported for bounded readers");
        CallbackBridge bridge = callbacks == null ? null : new CallbackBridge(callbacks);
        String[] result = inspectReaderNative(new StreamBridge(archive),
                cString(operation, "operation"), cString(optionsJson, "optionsJson"), bridge,
                callbacks != null && callbacks.onProgress() != null,
                callbacks != null && callbacks.isCancelled() != null);
        if (bridge != null && bridge.failure.get() != null)
            throw new ZarException("archive callback failed", bridge.failure.get());
        if (result == null || result.length != 2) throw new ZarException("JNI bridge returned an invalid result");
        if (result[1] != null) throw new ZarException(result[1]);
        if (result[0] == null) throw new ZarException("JNI bridge returned success without a response");
        return result[0];
    }

    private static byte[] cString(String value, String name) {
        Objects.requireNonNull(value, name);
        if (value.indexOf('\0') >= 0) throw new IllegalArgumentException(name + " contains NUL");
        try {
            ByteBuffer encoded = StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap(value));
            byte[] result = new byte[encoded.remaining()];
            encoded.get(result);
            return result;
        } catch (CharacterCodingException e) {
            throw new IllegalArgumentException(name + " contains invalid Unicode", e);
        }
    }

    /* Calls are synchronous. Each bridge and its resources remain owned by Java. */
    private static final class StreamBridge {
        private final InputStream input;
        private final OutputStream output;
        private final SeekableByteChannel channel;

        StreamBridge(InputStream input) { this.input = input; output = null; channel = null; }
        StreamBridge(OutputStream output) { input = null; this.output = output; channel = null; }
        StreamBridge(SeekableByteChannel channel) { input = null; output = null; this.channel = channel; }
        StreamBridge(InputStream input, OutputStream output) { this.input = input; this.output = output; channel = null; }

        private int read(byte[] bytes) throws IOException {
            int n = input != null ? input.read(bytes) : channel.read(ByteBuffer.wrap(bytes));
            if (n == 0 && bytes.length != 0) throw new IOException("stream read made no progress");
            return n < 0 ? 0 : n;
        }

        private int write(byte[] bytes) throws IOException {
            if (output != null) {
                output.write(bytes);
                return bytes.length;
            }
            int n = channel.write(ByteBuffer.wrap(bytes));
            if (n == 0 && bytes.length != 0) throw new IOException("stream write made no progress");
            return n;
        }

        private void flush() throws IOException {
            if (output != null) output.flush();
        }

        private long seek(int origin, long offset) throws IOException {
            long base = switch (origin) {
                case 0 -> 0;
                case 1 -> channel.position();
                case 2 -> channel.size();
                default -> throw new IOException("invalid seek origin");
            };
            try {
                long position = Math.addExact(base, offset);
                if (position < 0) throw new IOException("negative seek position");
                channel.position(position);
                return channel.position();
            } catch (ArithmeticException e) {
                throw new IOException("seek position overflow", e);
            }
        }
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

    private static final class RecoveryBridge {
        private final RecoveryConnector connector;
        private final List<Throwable> cleanupFailures = new ArrayList<>();
        private RecoveryConnection connection;
        private Throwable lastFailure;

        RecoveryBridge(RecoveryConnector connector) { this.connector = connector; }

        private StreamBridge connect() throws IOException {
            RecoveryConnection next = Objects.requireNonNull(connector.connect(), "connector returned null");
            try {
                StreamBridge stream = new StreamBridge(
                        Objects.requireNonNull(next.input(), "connection input"),
                        Objects.requireNonNull(next.output(), "connection output"));
                connection = next;
                lastFailure = null;
                return stream;
            } catch (RuntimeException | Error failure) {
                try { next.close(); } catch (Throwable cleanup) { cleanupFailures.add(cleanup); }
                throw failure;
            }
        }

        private int failed(Throwable failure) {
            lastFailure = failure;
            if (failure instanceof RecoveryException recovery) return switch (recovery.kind()) {
                case UNEXPECTED_EOF -> 2;
                case BROKEN_PIPE -> 3;
                case CONNECTION_ABORTED -> 4;
                case CONNECTION_RESET -> 5;
                case CONNECTION_REFUSED -> 6;
                case NOT_CONNECTED -> 7;
                case TIMED_OUT -> 8;
                case WOULD_BLOCK -> 9;
            };
            if (failure instanceof EOFException) return 2;
            if (failure instanceof SocketTimeoutException) return 8;
            return 1;
        }

        private void release() {
            RecoveryConnection current = connection;
            connection = null;
            try { current.close(); } catch (Throwable failure) { cleanupFailures.add(failure); }
        }

        private void finish(Throwable failure, String nativeError) throws IOException, ZarException {
            if (failure == null && nativeError != null)
                failure = lastFailure != null ? lastFailure : new ZarException(nativeError);
            if (!cleanupFailures.isEmpty()) {
                if (failure == null) failure = new IOException("recovery connection cleanup failed");
                for (Throwable cleanup : cleanupFailures) {
                    if (cleanup == failure)
                        failure.addSuppressed(new IOException("recovery connection cleanup failed", cleanup));
                    else
                        failure.addSuppressed(cleanup);
                }
            }
            if (failure instanceof IOException error) throw error;
            if (failure instanceof ZarException error) throw error;
            if (failure instanceof RuntimeException error) throw error;
            if (failure instanceof Error error) throw error;
            if (failure != null) throw new IOException("recovery callback failed", failure);
        }
    }

    private static void recoverable(StreamBridge endpoint, RecoveryConnector connector,
            StreamRecoveryOptions options, boolean sending) throws IOException, ZarException {
        RecoveryBridge recovery = new RecoveryBridge(Objects.requireNonNull(connector, "connector"));
        Objects.requireNonNull(options, "options");
        String nativeError = null;
        Throwable failure = null;
        try {
            nativeError = recoverableNative(endpoint, recovery, sending,
                    options.maxReconnects(), options.reconnectDelayMillis());
        } catch (Throwable error) {
            failure = error;
        }
        recovery.finish(failure, nativeError);
    }

    /** Sends without closing the source; each connection is closed by the operation. */
    public static void sendRecoverableStream(InputStream source, RecoveryConnector connector,
            StreamRecoveryOptions options) throws IOException, ZarException {
        recoverable(new StreamBridge(Objects.requireNonNull(source, "source")), connector, options, true);
    }

    public static void sendRecoverableStream(InputStream source, RecoveryConnector connector)
            throws IOException, ZarException {
        sendRecoverableStream(source, connector, StreamRecoveryOptions.defaults());
    }

    /** Receives without flushing or closing the destination. */
    public static void receiveRecoverableStream(OutputStream destination, RecoveryConnector connector,
            StreamRecoveryOptions options) throws IOException, ZarException {
        recoverable(new StreamBridge(Objects.requireNonNull(destination, "destination")), connector, options, false);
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

        private byte[] encode() {
            return ByteBuffer.allocate(20).putLong(streamId.getMostSignificantBits())
                    .putLong(streamId.getLeastSignificantBits()).putInt((int) blockIndex).array();
        }

        private static StreamBlockId decode(byte[] bytes) {
            ByteBuffer data = ByteBuffer.wrap(bytes);
            return new StreamBlockId(new UUID(data.getLong(), data.getLong()),
                    Integer.toUnsignedLong(data.getInt()));
        }
    }

    /**
     * Compressed transport over caller-owned streams. Close does not flush or close them.
     * Calls are serialized and callbacks must not reenter this object.
     */
    public static final class CompressedStream implements AutoCloseable {
        private static final Cleaner CLEANER = Cleaner.create();
        private static final int MAX_TRANSFER = 1024 * 1024;
        private final StreamBridge bridge;
        private final State state;
        private final Cleaner.Cleanable cleanable;

        private static final class State implements Runnable {
            private long handle;
            private boolean busy;
            State(long handle) { this.handle = handle; }
            private void begin() throws IOException {
                if (handle == 0) throw new IOException("compressed stream is closed");
                if (busy) throw new IOException("compressed stream callbacks cannot reenter the stream");
                busy = true;
            }
            @Override public synchronized void run() {
                if (handle != 0) {
                    compressedFreeNative(handle);
                    handle = 0;
                }
            }
        }

        public CompressedStream(InputStream input, OutputStream output) throws ZarException {
            this(input, output, false, null, null);
        }

        public CompressedStream(InputStream input, OutputStream output, boolean legacy,
                StreamBlockId nextWrite, StreamBlockId nextRead) throws ZarException {
            if (input == null && output == null) throw new IllegalArgumentException("input or output is required");
            if (legacy && (nextWrite != null || nextRead != null))
                throw new IllegalArgumentException("legacy streams cannot resume with block IDs");
            bridge = new StreamBridge(input, output);
            long handle = compressedNewNative(input != null, output != null, legacy,
                    nextWrite == null ? null : nextWrite.encode(), nextRead == null ? null : nextRead.encode());
            try {
                state = new State(handle);
                cleanable = CLEANER.register(this, state);
            } catch (RuntimeException | Error failure) {
                compressedFreeNative(handle);
                throw failure;
            }
        }

        /** Reads bytes, returning -1 at EOF, or 0 for an empty request. */
        public int read(byte[] bytes, int offset, int length) throws IOException, ZarException {
            Objects.checkFromIndexSize(offset, length, bytes.length);
            synchronized (state) {
                state.begin();
                try {
                    if (bridge.input == null) throw new IOException("transport is not readable");
                    int count = compressedReadNative(state.handle, bridge, bytes, offset, Math.min(length, MAX_TRANSFER));
                    return count == 0 && length != 0 ? -1 : count;
                } finally { state.busy = false; }
            }
        }

        /** Writes all bytes or throws; failures may leave partial transport output. */
        public void write(byte[] bytes, int offset, int length) throws IOException, ZarException {
            Objects.checkFromIndexSize(offset, length, bytes.length);
            synchronized (state) {
                state.begin();
                try {
                    if (bridge.output == null) throw new IOException("transport is not writable");
                    int total = 0;
                    while (total < length) {
                        int count = compressedWriteNative(state.handle, bridge, bytes, offset + total,
                                Math.min(length - total, MAX_TRANSFER));
                        if (count <= 0) throw new IOException("compressed stream made no write progress");
                        total += count;
                    }
                } finally { state.busy = false; }
            }
        }

        public void flush() throws IOException, ZarException {
            synchronized (state) {
                state.begin();
                try { compressedFlushNative(state.handle, bridge); }
                finally { state.busy = false; }
            }
        }

        private StreamBlockId blockId(int which) throws IOException, ZarException {
            synchronized (state) {
                state.begin();
                try {
                    byte[] bytes = compressedBlockIdNative(state.handle, which);
                    return bytes == null ? null : StreamBlockId.decode(bytes);
                } finally { state.busy = false; }
            }
        }

        public StreamBlockId lastWrittenBlock() throws IOException, ZarException { return blockId(0); }
        public StreamBlockId lastReadBlock() throws IOException, ZarException { return blockId(1); }
        public StreamBlockId nextWriteBlock() throws IOException, ZarException { return blockId(2); }

        /** Returns an input view whose close also closes this wrapper. */
        public InputStream inputStream() {
            if (bridge.input == null) throw new IllegalStateException("transport is not readable");
            return new InputStream() {
                @Override public int read() throws IOException {
                    byte[] byteValue = new byte[1];
                    return read(byteValue, 0, 1) < 0 ? -1 : Byte.toUnsignedInt(byteValue[0]);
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
            if (bridge.output == null) throw new IllegalStateException("transport is not writable");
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

        @Override public void close() throws IOException {
            synchronized (state) {
                if (state.busy) throw new IOException("compressed stream callbacks cannot reenter the stream");
                cleanable.clean();
            }
        }
    }

    /** Executes an operation with a JSON object request and returns its JSON response. */
    public static String executeJson(String operation, String requestJson)
            throws ZarException {
        Objects.requireNonNull(operation, "operation");
        Objects.requireNonNull(requestJson, "requestJson");
        if (operation.isEmpty() || operation.indexOf('\0') >= 0
                || requestJson.indexOf('\0') >= 0) {
            throw new ZarException("operation and request must be non-empty C-compatible strings");
        }
        String[] result = executeNative(
                operation.getBytes(StandardCharsets.UTF_8),
                requestJson.getBytes(StandardCharsets.UTF_8));
        if (result == null || result.length != 2) {
            throw new ZarException("JNI bridge returned an invalid result");
        }
        if (result[1] != null) {
            throw new ZarException(result[1]);
        }
        if (result[0] == null) {
            throw new ZarException("JNI bridge returned success without a response");
        }
        return result[0];
    }

    /** Executes an operation with progress, cooperative cancellation and overwrite callbacks. */
    public static String executeJson(String operation, String requestJson, ArchiveCallbacks callbacks)
            throws ZarException {
        Objects.requireNonNull(operation, "operation");
        Objects.requireNonNull(requestJson, "requestJson");
        Objects.requireNonNull(callbacks, "callbacks");
        if (operation.isEmpty() || operation.indexOf('\0') >= 0 || requestJson.indexOf('\0') >= 0)
            throw new ZarException("operation and request must be non-empty C-compatible strings");
        var bridge = new CallbackBridge(callbacks);
        String[] result = executeWithCallbacksNative(operation.getBytes(StandardCharsets.UTF_8),
                requestJson.getBytes(StandardCharsets.UTF_8), bridge, callbacks.onProgress() != null,
                callbacks.isCancelled() != null, callbacks.confirmOverwrite() != null);
        Throwable failure = bridge.failure.get();
        if (failure != null) throw new ZarException("archive callback failed", failure);
        if (result == null || result.length != 2) throw new ZarException("JNI bridge returned an invalid result");
        if (result[1] != null) throw new ZarException(result[1]);
        if (result[0] == null) throw new ZarException("JNI bridge returned success without a response");
        return result[0];
    }

    private static final class CallbackBridge {
        private final ArchiveCallbacks callbacks;
        private final AtomicReference<Throwable> failure = new AtomicReference<>();
        CallbackBridge(ArchiveCallbacks callbacks) { this.callbacks = callbacks; }

        private int event(int kind, String message, long value) {
            if (failure.get() != null) return 1;
            try {
                callbacks.onProgress().onProgress(ProgressEvent.values()[kind], message, value);
                return 0;
            } catch (Throwable e) {
                failure.compareAndSet(null, e);
                return 1;
            }
        }

        private int cancelled() {
            if (failure.get() != null) return -1;
            try {
                return callbacks.isCancelled().isCancelled() ? 1 : 0;
            } catch (Throwable e) {
                failure.compareAndSet(null, e);
                return -1;
            }
        }

        private int confirm(String prompt) {
            if (failure.get() != null) return -1;
            try {
                return Objects.requireNonNull(callbacks.confirmOverwrite().confirm(prompt),
                        "overwrite decision").ordinal();
            } catch (Throwable e) {
                failure.compareAndSet(null, e);
                return -1;
            }
        }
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
        var entries = Map.copyOf(passwords);
        byte[][] from = new byte[pairs.size()][];
        byte[][] to = new byte[pairs.size()][];
        for (int i = 0; i < pairs.size(); i++) {
            from[i] = cString(pairs.get(i).from(), "from");
            to[i] = cString(pairs.get(i).to(), "to");
        }
        byte[][] commits = new byte[entries.size()][];
        byte[][] values = new byte[entries.size()][];
        int index = 0;
        for (var entry : entries.entrySet()) {
            commits[index] = cString(entry.getKey(), "password commit");
            values[index++] = entry.getValue();
        }
        String error = renameEntriesNative(cString(archive.toString(), "archive"), from, to,
                base == null ? null : cString(base.toString(), "base"), password, commits, values,
                aead == null ? null : cString(aead, "aead"),
                encryptionScope == null ? null : cString(encryptionScope, "encryption scope"));
        if (error != null) throw new ZarException(error);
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
     * Removes selected commits. A null output replaces the source archive.
     * Returns whether all retained headers were replay-validated. Passwords may
     * contain arbitrary bytes; callers own and must clear their own arrays.
     */
    public static boolean removeArchiveCommits(Path archive, List<String> commits, Path output,
            byte[] password, Map<String, byte[]> passwords) throws ZarException {
        Objects.requireNonNull(archive, "archive");
        var ids = List.copyOf(commits);
        var passwordEntries = Map.copyOf(passwords);
        byte[][] commitBytes = new byte[ids.size()][];
        for (int i = 0; i < ids.size(); i++) commitBytes[i] = cString(ids.get(i), "commit");
        byte[][] passwordCommits = new byte[passwordEntries.size()][];
        byte[][] passwordBytes = new byte[passwordEntries.size()][];
        int index = 0;
        for (var entry : passwordEntries.entrySet()) {
            passwordCommits[index] = cString(entry.getKey(), "password commit");
            passwordBytes[index++] = Objects.requireNonNull(entry.getValue(), "password");
        }
        int[] validated = new int[1];
        String error = removeCommitsNative(cString(archive.toString(), "archive"), commitBytes,
                output == null ? null : cString(output.toString(), "output"),
                password, passwordCommits, passwordBytes, validated);
        if (error != null) throw new ZarException(error);
        return validated[0] != 0;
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
