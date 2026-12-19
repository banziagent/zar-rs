using System.Reflection;
using System.Runtime.ExceptionServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;

namespace Zar;

public enum ProgressEvent : uint
{
    Message, Advance, Total, StartPhase, ResetPhase, InputSummary, ExtractionSummary, Warning
}

public enum OverwriteDecision
{
    Yes, No, Always, Never
}

/// <summary>Callbacks may run concurrently on native worker threads.</summary>
public sealed class ArchiveCallbacks
{
    public Action<ProgressEvent, string, ulong>? OnProgress { get; init; }
    public Func<bool>? IsCancelled { get; init; }
    public Func<string, OverwriteDecision>? ConfirmOverwrite { get; init; }
}

/// <summary>
/// C# wrapper for the ZAR archive library. Generic operations use the
/// czarlib JSON C ABI. Requests may be JSON strings or any object serializable
/// to a JSON object (for example a dictionary or an anonymous type).
/// </summary>
public static partial class ZarLibrary
{
    private const string NativeName = "czarlib";

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        DefaultIgnoreCondition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull,
    };

    [DllImport(NativeName, CallingConvention = CallingConvention.Cdecl)]
    private static extern int czarlib_execute_json(byte[] operation, byte[] requestJson, out IntPtr responseJson, out IntPtr errorMessage);

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int NativeProgressEvent(IntPtr context, uint kind, IntPtr message, ulong value);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int NativeIsCancelled(IntPtr context);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int NativeConfirmOverwrite(IntPtr context, IntPtr prompt);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeProgressCallbacks
    {
        public IntPtr Context;
        public IntPtr Event;
        public IntPtr IsCancelled;
        public IntPtr ConfirmOverwrite;
    }

    [DllImport(NativeName, CallingConvention = CallingConvention.Cdecl)]
    private static extern int czarlib_execute_json_with_callbacks(
        byte[] operation, byte[] requestJson, in NativeProgressCallbacks callbacks,
        out IntPtr responseJson, out IntPtr errorMessage);

    [DllImport(NativeName, CallingConvention = CallingConvention.Cdecl)]
    private static extern void czarlib_string_free(IntPtr value);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeBytes
    {
        public IntPtr Data;
        public nuint Length;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeCommitPassword
    {
        public IntPtr Commit;
        public NativeBytes Password;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeArchiveRename
    {
        public IntPtr From;
        public IntPtr To;
    }

    [DllImport(NativeName, CallingConvention = CallingConvention.Cdecl)]
    private static extern int czarlib_rename_archive_entries(
        byte[] archive, [In] NativeArchiveRename[] renames, nuint renameCount,
        byte[]? baseArchive, IntPtr password, [In] NativeCommitPassword[] passwords,
        nuint passwordCount, byte[]? aead, byte[]? scope, out IntPtr errorMessage);

    static ZarLibrary()
    {
        NativeLibrary.SetDllImportResolver(typeof(ZarLibrary).Assembly, Resolve);
    }

    private static IntPtr Resolve(string name, Assembly assembly, DllImportSearchPath? path)
    {
        if (name != NativeName)
        {
            return IntPtr.Zero;
        }
        foreach (var candidate in Candidates())
        {
            if (File.Exists(candidate) && NativeLibrary.TryLoad(candidate, out var handle))
            {
                return handle;
            }
        }
        return NativeLibrary.TryLoad(NativeName, assembly, path, out var fallback) ? fallback : IntPtr.Zero;
    }

    private static IEnumerable<string> Candidates()
    {
        var file = RuntimeInformation.IsOSPlatform(OSPlatform.Windows) ? "czarlib.dll"
            : RuntimeInformation.IsOSPlatform(OSPlatform.OSX) ? "libczarlib.dylib"
            : "libczarlib.so";

        var explicitPath = Environment.GetEnvironmentVariable("ZAR_LIBRARY");
        if (!string.IsNullOrEmpty(explicitPath))
        {
            yield return explicitPath;
        }
        yield return Path.Combine(AppContext.BaseDirectory, file);
        foreach (var start in new[] { AppContext.BaseDirectory, Directory.GetCurrentDirectory() })
        {
            for (var dir = new DirectoryInfo(start); dir != null; dir = dir.Parent)
            {
                yield return Path.Combine(dir.FullName, "target", "debug", file);
                yield return Path.Combine(dir.FullName, "target", "release", file);
            }
        }
    }

    private static byte[] Utf8Z(string value)
    {
        if (value.Contains('\0'))
        {
            throw new ZarException(0, "string arguments must not contain NUL");
        }
        var bytes = new byte[Encoding.UTF8.GetByteCount(value) + 1];
        Encoding.UTF8.GetBytes(value, 0, value.Length, bytes, 0);
        return bytes;
    }

    private static string? TakeString(IntPtr pointer)
    {
        if (pointer == IntPtr.Zero)
        {
            return null;
        }
        try
        {
            return Marshal.PtrToStringUTF8(pointer);
        }
        finally
        {
            czarlib_string_free(pointer);
        }
    }

    /// <summary>Executes one operation with a JSON request and returns the JSON response.</summary>
    public static string ExecuteJson(string operation, string requestJson)
    {
        ArgumentNullException.ThrowIfNull(operation);
        ArgumentNullException.ThrowIfNull(requestJson);
        if (operation.Length == 0)
        {
            throw new ZarException(0, "operation must not be empty");
        }
        var status = czarlib_execute_json(Utf8Z(operation), Utf8Z(requestJson), out var response, out var error);
        var responseText = TakeString(response);
        var errorText = TakeString(error);
        if (status != 0)
        {
            throw new ZarException(status, errorText ?? $"czarlib failed with status {status}");
        }
        return responseText ?? throw new ZarException(2, "czarlib returned no response");
    }

    /// <summary>Executes a progress-enabled operation with synchronous callbacks.</summary>
    public static string ExecuteJson(string operation, string requestJson, ArchiveCallbacks callbacks)
    {
        ArgumentNullException.ThrowIfNull(operation);
        ArgumentNullException.ThrowIfNull(requestJson);
        ArgumentNullException.ThrowIfNull(callbacks);
        if (operation.Length == 0) throw new ZarException(0, "operation must not be empty");
        var gate = new object();
        ExceptionDispatchInfo? failure = null;
        void Record(Exception error)
        {
            lock (gate) failure ??= ExceptionDispatchInfo.Capture(error);
        }
        bool Failed()
        {
            lock (gate) return failure is not null;
        }
        NativeProgressEvent? progress = callbacks.OnProgress is null ? null : (_, kind, message, value) =>
        {
            if (Failed()) return 1;
            try
            {
                callbacks.OnProgress((ProgressEvent)kind, Marshal.PtrToStringUTF8(message)
                    ?? throw new InvalidOperationException("Native progress message is null."), value);
                return 0;
            }
            catch (Exception error) { Record(error); return 1; }
        };
        NativeIsCancelled? cancelled = callbacks.IsCancelled is null ? null : _ =>
        {
            if (Failed()) return -1;
            try { return callbacks.IsCancelled() ? 1 : 0; }
            catch (Exception error) { Record(error); return -1; }
        };
        NativeConfirmOverwrite? confirm = callbacks.ConfirmOverwrite is null ? null : (_, prompt) =>
        {
            if (Failed()) return -1;
            try
            {
                var decision = callbacks.ConfirmOverwrite(Marshal.PtrToStringUTF8(prompt)
                    ?? throw new InvalidOperationException("Native overwrite prompt is null."));
                return decision is >= OverwriteDecision.Yes and <= OverwriteDecision.Never
                    ? (int)decision
                    : throw new InvalidOperationException("Invalid overwrite decision.");
            }
            catch (Exception error) { Record(error); return -1; }
        };
        var native = new NativeProgressCallbacks
        {
            Event = progress is null ? IntPtr.Zero : Marshal.GetFunctionPointerForDelegate(progress),
            IsCancelled = cancelled is null ? IntPtr.Zero : Marshal.GetFunctionPointerForDelegate(cancelled),
            ConfirmOverwrite = confirm is null ? IntPtr.Zero : Marshal.GetFunctionPointerForDelegate(confirm),
        };
        var status = czarlib_execute_json_with_callbacks(
            Utf8Z(operation), Utf8Z(requestJson), in native, out var response, out var error);
        GC.KeepAlive(progress);
        GC.KeepAlive(cancelled);
        GC.KeepAlive(confirm);
        var responseText = TakeString(response);
        var errorText = TakeString(error);
        failure?.Throw();
        if (status != 0) throw new ZarException(status, errorText ?? $"czarlib failed with status {status}");
        return responseText ?? throw new ZarException(2, "czarlib returned no response");
    }

    /// <summary>Executes a progress-enabled operation with a JSON string or serializable request.</summary>
    public static string Execute(string operation, object request, ArchiveCallbacks callbacks) =>
        ExecuteJson(operation, request as string ?? JsonSerializer.Serialize(request, JsonOptions), callbacks);

    /// <summary>Executes one operation. The request is a JSON string or an object serialized to JSON.</summary>
    public static string Execute(string operation, object request) =>
        ExecuteJson(operation, request as string ?? JsonSerializer.Serialize(request, JsonOptions));

    public static string CreateArchive(object request) => Execute("create_archive", request);
    public static string AddArchive(object request) => Execute("add_archive", request);
    public static string ExportArchive(object request) => Execute("export_archive", request);
    public static string AddOverlay(object request) => Execute("add_overlay", request);
    public static string CreateOverlayArchive(object request) => Execute("create_overlay_archive", request);
    public static string SaveOverlayArchive(object request) => Execute("save_overlay_archive", request);
    public static string CombineArchives(object request) => Execute("combine_archives", request);
    public static string RemoveOverlayEntries(object request) => Execute("remove_overlay_entries", request);
    public static string ListArchiveWithOverlay(object request) => Execute("list_archive_with_overlay", request);
    public static string ReadCustomMetadataWithOverlay(object request) => Execute("read_custom_metadata_with_overlay", request);
    public static string UpdateOverlayCustomMetadata(object request) => Execute("update_overlay_custom_metadata", request);
    public static string RemoveArchive(object request) => Execute("remove_archive", request);

    /// <summary>Moves archive-relative entries in one commit, optionally against an overlay base.
    /// Password unlocks history and encrypts the new commit; per-commit passwords override it
    /// for history. A null password disables new encryption; an empty array is an empty password.</summary>
    public static void RenameArchiveEntries(
        string archive, IReadOnlyList<(string From, string To)> renames, string? baseArchive = null,
        byte[]? password = null, IReadOnlyDictionary<string, byte[]>? passwords = null,
        string? aead = null, string? encryptionScope = null)
    {
        ArgumentNullException.ThrowIfNull(archive);
        ArgumentNullException.ThrowIfNull(renames);
        if (renames.Count == 0)
        {
            throw new ArgumentException("At least one rename is required.", nameof(renames));
        }
        static byte[] Text(string value)
        {
            ArgumentNullException.ThrowIfNull(value);
            if (value.Contains('\0'))
            {
                throw new ArgumentException("String arguments must not contain NUL.");
            }
            return new UTF8Encoding(false, true).GetBytes(value + '\0');
        }
        var handles = new List<GCHandle>();
        IntPtr Pin(Array value)
        {
            var handle = GCHandle.Alloc(value, GCHandleType.Pinned);
            handles.Add(handle);
            return handle.AddrOfPinnedObject();
        }
        NativeBytes PinPassword(byte[] value)
        {
            ArgumentNullException.ThrowIfNull(value);
            return new NativeBytes
            {
                Data = Pin(value.Length == 0 ? new byte[1] : value),
                Length = (nuint)value.Length,
            };
        }
        try
        {
            var pairs = new NativeArchiveRename[renames.Count];
            for (var i = 0; i < pairs.Length; i++)
            {
                pairs[i] = new NativeArchiveRename
                {
                    From = Pin(Text(renames[i].From)),
                    To = Pin(Text(renames[i].To)),
                };
            }
            var entries = new NativeCommitPassword[passwords?.Count ?? 0];
            var index = 0;
            if (passwords != null)
            {
                foreach (var entry in passwords)
                {
                    entries[index++] = new NativeCommitPassword
                    {
                        Commit = Pin(Text(entry.Key)),
                        Password = PinPassword(entry.Value),
                    };
                }
            }
            var defaultPassword = password == null
                ? IntPtr.Zero
                : Pin(new[] { PinPassword(password) });
            var status = czarlib_rename_archive_entries(
                Text(archive), pairs, (nuint)pairs.Length,
                baseArchive == null ? null : Text(baseArchive), defaultPassword,
                entries, (nuint)entries.Length, aead == null ? null : Text(aead),
                encryptionScope == null ? null : Text(encryptionScope), out var error);
            var message = TakeString(error);
            if (status != 0)
            {
                throw new ZarException(status, message ?? $"czarlib failed with status {status}");
            }
        }
        finally
        {
            foreach (var handle in handles)
            {
                handle.Free();
            }
        }
    }

    public static Dictionary<string, JsonElement> ReadCustomMetadata(object request)
    {
        using var document = JsonDocument.Parse(Execute("read_custom_metadata", request));
        var metadata = new Dictionary<string, JsonElement>();
        foreach (var property in document.RootElement.EnumerateObject())
        {
            metadata.Add(property.Name, property.Value.Clone());
        }
        return metadata;
    }

    public static string UpdateCustomMetadata(object request) => Execute("update_custom_metadata", request);
    public static string JoinArchive(object request) => Execute("join_archive", request);
    public static string UndoArchive(object request) => Execute("undo_archive", request);
    /// <summary>Removes selected commits and returns whether retained history was replay-validated.
    /// When output is null, the input archive is replaced.</summary>
    public static bool RemoveArchiveCommits(
        string archive, IReadOnlyList<string> commits, string? output = null,
        string? password = null, IReadOnlyDictionary<string, string>? passwords = null)
    {
        using var result = JsonDocument.Parse(Execute("remove_archive_commits",
            new { archive, commits, output, password, passwords }));
        return result.RootElement.GetProperty("replay_validated").GetBoolean();
    }

    /// <summary>Converts password bytes to the JSON number-array representation.</summary>
    public static int[] PasswordBytes(ReadOnlySpan<byte> password)
    {
        var result = new int[password.Length];
        for (var i = 0; i < password.Length; i++)
            result[i] = password[i];
        return result;
    }

    /// <summary>Removes commits using arbitrary password bytes.</summary>
    public static bool RemoveArchiveCommitsBytes(
        string archive, IReadOnlyList<string> commits, string? output = null,
        byte[]? password = null, IReadOnlyDictionary<string, byte[]>? passwords = null)
    {
        var entries = passwords?.ToDictionary(entry => entry.Key, entry => PasswordBytes(entry.Value));
        using var result = JsonDocument.Parse(Execute("remove_archive_commits",
            new { archive, commits, output, password = password == null ? null : PasswordBytes(password), passwords = entries }));
        return result.RootElement.GetProperty("replay_validated").GetBoolean();
    }

    public static string EncryptArchiveCommits(object request) => Execute("encrypt_archive_commits", request);
    public static string ChangeEncryptionForCommits(object request) => Execute("change_encryption_for_commits", request);
    public static string DecryptArchiveCommits(object request) => Execute("decrypt_archive_commits", request);
    public static string CheckArchive(object request) => Execute("check_archive", request);
    public static string InfoArchive(object request) => Execute("info_archive", request);
    public static string CrossCommitReferences(object request) => Execute("cross_commit_references", request);
    public static string ListArchive(object request) => Execute("list_archive", request);
    public static string DiffArchive(object request) => Execute("diff_archive", request);
    public static string UpdateCommitDetails(object request) => Execute("update_commit_details", request);
    public static string GrepArchive(object request) => Execute("grep_archive", request);
    public static string ExtractArchive(object request) => Execute("extract_archive", request);

    /// <summary>Extracts into memory and returns archive path to file bytes.</summary>
    public static Dictionary<string, byte[]> ExtractArchiveToMemory(object request)
    {
        using var document = JsonDocument.Parse(Execute("extract_archive_to_memory", request));
        var files = new Dictionary<string, byte[]>();
        foreach (var property in document.RootElement.EnumerateObject())
        {
            var bytes = new byte[property.Value.GetArrayLength()];
            var index = 0;
            foreach (var value in property.Value.EnumerateArray())
            {
                bytes[index++] = value.GetByte();
            }
            files[property.Name] = bytes;
        }
        return files;
    }
}
